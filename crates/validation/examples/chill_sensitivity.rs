//! Sensitivity of an NBS 9264 chilldown solve to a relative perturbation of
//! the initial wall temperature (docs/dev/porting-record.md, "FINDING 1 follow-up").  Rust
//! half of `scripts/rust-port/chill-sensitivity.ts`, same protocol: build the
//! report's "P" configuration of a Table-6 row, set every solid node's initial
//! temperature to T0·(1 + eps), solve, evaluate the report's knee definition
//! (station 4, T_sat(P_local) + 15 K).
//!
//! ```text
//! cargo run -p openflume-validation --release --example chill_sensitivity -- \
//!     --row=subLN2-P61.74 [--N=3] [--dt=5] [--eps=0,1e-15,1e-13] [--backend=heos|tabular] [--out=file.json]
//! ```
//!
//! `--backend` (default: the default backend) is the real-fluid backend of the
//! network and of the knee's saturation temperature, as in the report.
//! `--T0=K` replaces the measured initial wall temperature (the report's
//! 300 K-start variant: `--T0=300`); `--run=nbs9264-figNN` solves a trace run
//! instead of a Table-6 row (the report's trace configuration: N = 6, 300 s,
//! the run's measured initial wall temperature).  Each RESULT line also
//! carries the knee at stations 1–4 (`kneeStationsS`).
//!
//! Prints one `RESULT {json}` line per eps; with `--out` the end-node and
//! outlet histories are written (the TypeScript script's layout) for the
//! mechanism analysis.

use std::time::Instant;

use openflume_core::fluids::FluidModelExt;
use openflume_core::schema::Param;
use openflume_core::transient::{TransientOptions, solve_transient};
use openflume_validation::chilldown_metric::{ChilldownMetricInput, predicted_chilldown_time};
use openflume_validation::data::RunFluid;
use openflume_validation::nbs_chilldown::*;
use openflume_validation::nbs_initial_temperature::{
    initial_wall_temperature_for_point, initial_wall_temperature_for_run,
};
use openflume_validation::nbs_trace_corpus::get_trace_run;
use openflume_validation::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend, real_fluid};
use openflume_validation::reports::chilldown_solves::{
    SolveSpec, build_spec_config, spec_conditions,
};
use serde_json::{Value, json};

fn arg(name: &str) -> Option<String> {
    let key = format!("--{name}=");
    std::env::args().find_map(|a| a.strip_prefix(&key).map(str::to_string))
}

fn main() {
    let row = arg("row").unwrap_or_else(|| "subLN2-P61.74".into());
    let n: usize = arg("N").map_or(3, |s| s.parse().unwrap());
    let eps_list: Vec<f64> = arg("eps").map_or(vec![0.0], |s| {
        s.split(',').map(|x| x.parse().unwrap()).collect()
    });
    let out = arg("out");
    let backend = arg("backend").map_or(DEFAULT_REAL_FLUID_BACKEND, |s| {
        PropertyBackend::parse(&s).expect("--backend=heos|tabular")
    });
    let t0_override: Option<f64> = arg("T0").map(|s| s.parse().unwrap());
    let (spec, t0w) = if let Some(run_id) = arg("run") {
        let run = get_trace_run(&run_id).expect("unknown run");
        let lh2 = run.fluid == RunFluid::Lh2;
        let dt = arg("dt").map_or(
            if lh2 {
                NBS_TIME_STEP_S.lh2
            } else {
                NBS_TIME_STEP_S.ln2
            },
            |s| s.parse().unwrap(),
        );
        let t0w = t0_override.unwrap_or_else(|| initial_wall_temperature_for_run(run));
        let n = arg("N").map_or(6, |s| s.parse().unwrap());
        (SolveSpec::new(&run.run_id, n, dt, 300.0), t0w)
    } else {
        let p = nbs_chilldown_data()
            .iter()
            .find(|x| x.id == row)
            .expect("unknown row");
        let dt = arg("dt").map_or(
            match p.fluid {
                ChilldownFluid::Ln2 => NBS_TIME_STEP_S.ln2,
                ChilldownFluid::Lh2 => NBS_TIME_STEP_S.lh2,
            },
            |s| s.parse().unwrap(),
        );
        let t0w = t0_override.unwrap_or_else(|| initial_wall_temperature_for_point(p).k);
        (
            SolveSpec::new(
                &p.id,
                n,
                dt,
                chilldown_horizon_s(p.experimental_chilldown_time_s),
            ),
            t0w,
        )
    };
    let (n, dt) = (spec.n, spec.dt_s);
    let spec = SolveSpec {
        initial_k: Some(t0w),
        backend: Some(backend),
        ..spec
    };
    let c = spec_conditions(&spec).unwrap();
    let fluid = real_fluid(c.fluid_name, backend).unwrap();
    let sat = |pp: f64| fluid.saturation_temperature(pp).unwrap_or(f64::NAN);

    for eps in eps_list {
        let mut cfg = build_spec_config(&spec).unwrap();
        for s in cfg.solid_nodes.as_mut().unwrap() {
            s.temperature = Param::Value(t0w * (1.0 + eps));
        }
        let cv = serde_json::to_value(&cfg).unwrap();
        let t_start = Instant::now();
        let res = solve_transient(&cfg, TransientOptions::default()).unwrap();
        let pos_x = |v: &Value| {
            v["position"]["x"]
                .as_f64()
                .unwrap_or_else(|| v["x"].as_f64().unwrap())
        };
        let solid_v = cv["solidNodes"].as_array().unwrap();
        let node_v = cv["nodes"].as_array().unwrap();
        let solids = res.solid_nodes.as_ref().unwrap();
        let wall_x: Vec<f64> = solid_v.iter().map(pos_x).collect();
        let wall_t: Vec<Vec<f64>> = solid_v
            .iter()
            .map(|s| solids[s["id"].as_str().unwrap()].temperature.clone())
            .collect();
        let fluid_x: Vec<f64> = node_v.iter().map(pos_x).collect();
        let fluid_p: Vec<Vec<f64>> = node_v
            .iter()
            .map(|nd| res.nodes[nd["id"].as_str().unwrap()].pressure.clone())
            .collect();
        let input = ChilldownMetricInput {
            times_s: &res.times,
            wall_x_m: &wall_x,
            wall_traces_k: &wall_t,
            fluid_x_m: &fluid_x,
            pressure_traces_pa: &fluid_p,
            inlet_liquid_temp_k: c
                .inlet_temperature_k
                .unwrap_or_else(|| sat(c.driving_pressure_pa)),
            saturation_temperature_k: &sat,
        };
        let m = predicted_chilldown_time(&input, &DEFAULT_CHILLDOWN_TIME_DEFINITION).unwrap();
        let knees: Vec<Option<f64>> = Station::ALL
            .iter()
            .map(|&station| {
                predicted_chilldown_time(
                    &input,
                    &ChilldownTimeDefinition {
                        station,
                        ..DEFAULT_CHILLDOWN_TIME_DEFINITION
                    },
                )
                .ok()
                .and_then(|k| k.time_s)
            })
            .collect();
        let sr = res.step_residuals_scaled.clone().unwrap_or_default();
        println!(
            "RESULT {}",
            json!({
                "side": "rust", "backend": backend.as_str(), "row": spec.id, "N": n, "dt": dt, "eps": eps,
                "T0wall": t0w * (1.0 + eps),
                "kneeS": m.time_s, "kneeStationsS": knees, "thresholdK": m.threshold_k,
                "pLocalLatePa": m.p_local_late_pa,
                "stalled": sr.iter().filter(|x| **x > 0.01).count(),
                "converged": res.converged,
                "wallS": t_start.elapsed().as_secs_f64(),
            })
        );
        if let Some(path) = &out {
            let rv = serde_json::to_value(&res).unwrap();
            let nodes: serde_json::Map<String, Value> = node_v
                .iter()
                .map(|nd| {
                    let id = nd["id"].as_str().unwrap();
                    let h = &rv["nodes"][id];
                    (
                        id.to_string(),
                        json!({
                            "type": nd["type"], "pressure": h["pressure"],
                            "temperature": h["temperature"], "density": h["density"],
                            "enthalpy": h["enthalpy"], "quality": h["quality"],
                            "phase": h["phase"],
                        }),
                    )
                })
                .collect();
            let conductors: serde_json::Map<String, Value> = cv["conductors"]
                .as_array()
                .map(|a| a.iter())
                .into_iter()
                .flatten()
                .map(|k| {
                    let id = k["id"].as_str().unwrap();
                    let h = &rv["conductors"][id];
                    (
                        id.to_string(),
                        json!({"heatRate": h["heatRate"], "h": h["heatTransferCoeff"]}),
                    )
                })
                .collect();
            let hist = json!({
                "times": rv["times"], "nodes": nodes, "solid": rv["solidNodes"],
                "mdot": rv["branches"].as_object().unwrap().iter()
                    .map(|(k, v)| (k.clone(), v["mdot"].clone()))
                    .collect::<serde_json::Map<String, Value>>(),
                "conductors": conductors,
                "stepResidualsScaled": rv["stepResidualsScaled"],
                "stepNewtonIterations": rv["stepNewtonIterations"],
                "stepOuterIterations": rv["stepOuterIterations"],
            });
            let file = format!("{}.eps{eps:e}.json", path.trim_end_matches(".json"));
            std::fs::write(file, serde_json::to_string(&hist).unwrap()).unwrap();
        }
    }
}
