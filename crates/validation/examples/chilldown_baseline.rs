//! Manual, timeout-guarded baseline sweep for the NBS/GFSSP Table-6 LN₂
//! chilldown cases (`scripts/chilldown-baseline.ts`; too slow for CI).
//!
//! ```text
//! cargo run -p openflume-validation --release --example chilldown_baseline -- \
//!     [--n=3,4,6] [--groups=sat,sub] [--timeout=280] [--tag=label] \
//!     [--outletT=300] [--initialT=300] [--dt=10]
//! ```
//!
//! For every (group, driving pressure, N) it solves the NBS wall / flow model
//! line with fixed stepping (adaptive stepping makes dt a discontinuous
//! function of the parameters), computes the predicted chilldown time at the
//! true station positions with the smooth crossing, and prints a markdown
//! table (N | driving P | exp (NBS) | GFSSP | ours | errors), then the
//! definitional-sensitivity rows (threshold margins, station choice).

use std::time::Instant;

use openflume_core::fluids::{FluidModelExt, RealFluid};
use openflume_validation::chilldown_metric::{
    ChilldownMetricInput, ChilldownMetricResult, predicted_chilldown_time_sweep,
};
use openflume_validation::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use openflume_validation::nbs_chilldown::*;

fn arg<T>(name: &str, dflt: T, parse: impl Fn(&str) -> T) -> T {
    let key = format!("--{name}=");
    std::env::args()
        .find_map(|a| a.strip_prefix(&key).map(&parse))
        .unwrap_or(dflt)
}

fn main() {
    let n_list = arg("n", vec![3usize, 4], |s| {
        s.split(',').filter_map(|x| x.parse().ok()).collect()
    });
    let groups = arg("groups", vec!["sat".to_string(), "sub".to_string()], |s| {
        s.split(',').map(str::to_string).collect()
    });
    let timeout_s = arg("timeout", 280.0, |s| s.parse().unwrap());
    let tag = arg("tag", String::new(), str::to_string);
    let outlet_t = arg("outletT", 300.0, |s| s.parse().unwrap());
    let initial_t = arg("initialT", 300.0, |s| s.parse().unwrap());
    let dt = arg("dt", 10.0, |s| s.parse().unwrap());

    let primary = DEFAULT_CHILLDOWN_TIME_DEFINITION;
    let def = |station: Station, th: ChilldownThreshold| ChilldownTimeDefinition {
        station,
        threshold: th,
    };
    let defs = [
        primary,
        def(
            Station::S4,
            ChilldownThreshold::AboveLocalTsat { margin_k: 5.0 },
        ),
        def(
            Station::S4,
            ChilldownThreshold::AboveLocalTsat { margin_k: 30.0 },
        ),
        def(
            Station::S4,
            ChilldownThreshold::AboveInletLiquid { margin_k: 15.0 },
        ),
        def(Station::S4, ChilldownThreshold::Fixed { value_k: 100.0 }),
        def(
            Station::S3,
            ChilldownThreshold::AboveLocalTsat { margin_k: 15.0 },
        ),
    ];
    let fluid = RealFluid::new("Nitrogen").expect("nitrogen");
    let mut points: Vec<&ChilldownDataPoint> = Vec::new();
    if groups.iter().any(|g| g == "sat") {
        points.extend(get_chilldown_points(
            ChilldownFluid::Ln2,
            InletCondition::Saturated,
        ));
    }
    if groups.iter().any(|g| g == "sub") {
        points.extend(get_chilldown_points(
            ChilldownFluid::Ln2,
            InletCondition::Subcooled,
        ));
    }
    println!(
        "\n<!-- chilldown-baseline run {tag} N={n_list:?} groups={groups:?} timeout={timeout_s}s outletT={outlet_t} -->\n"
    );
    println!(
        "L={} m, dt={dt} s fixed, upwind outlet-wall coupling, outletT={outlet_t} K, initialT={initial_t} K, primary def: station 4, Tsat_local+15 K\n",
        NBS_CHILLDOWN_RIG.length_m
    );
    println!(
        "| group | N | P_drive (psia) | exp (s) | GFSSP (s) | ours (s) | our err | GFSSP err | solve (s) | conv |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let mut sens_rows: Vec<String> = Vec::new();
    for &n in &n_list {
        for p in &points {
            let subcooled = p.inlet_condition == InletCondition::Subcooled;
            let g = if subcooled { "sub" } else { "sat" };
            let cfg = build_chilldown_two_phase(&ChilldownOptions {
                segments: Some(n),
                length: Some(NBS_CHILLDOWN_RIG.length_m),
                driving_pressure: Some(p.driving_pressure.pa),
                outlet_pressure: Some(101325.0),
                outlet_temperature: Some(outlet_t),
                initial_temperature: Some(initial_t),
                inlet_temperature: if subcooled {
                    p.subcooled_at_temperature.as_ref().map(|t| t.k)
                } else {
                    None
                },
                end_node_layout: Some(NBS_LINE_WALL_MODEL.end_node_layout),
                end_wall_lumping: Some(NBS_LINE_WALL_MODEL.end_wall_lumping),
                wall_material: Some(NBS_LINE_WALL_MODEL.wall_material),
                longitudinal_inertia: Some(NBS_LINE_FLOW_MODEL.longitudinal_inertia),
                inlet_restriction_k: Some(NBS_LINE_FLOW_MODEL.inlet_restriction_k),
                dt: Some(dt),
                end_time: Some(if subcooled { 360.0 } else { 300.0 }),
                time_stepping: Some("fixed"),
                ..Default::default()
            })
            .expect("builder");
            let t0 = Instant::now();
            let res = openflume_core::transient::solve_transient(
                &cfg,
                openflume_core::transient::TransientOptions {
                    should_abort: Some(Box::new(move || t0.elapsed().as_secs_f64() > timeout_s)),
                    ..Default::default()
                },
            )
            .expect("solve");
            let solve_s = t0.elapsed().as_secs_f64();
            let psia = p.driving_pressure.psia;
            let timed_out = res.aborted == Some(true) || solve_s > timeout_s;
            if timed_out {
                println!(
                    "| {g} | {n} | {psia} | {} | {} | **timeout** | — | — | {solve_s:.0} | {} |",
                    p.experimental_chilldown_time_s,
                    p.gfssp_predicted_chilldown_time_s,
                    res.converged
                );
                sens_rows.push(format!("| {g} | {n} | {psia} | — | — | — | — | — |"));
                continue;
            }
            let pos = |v: &serde_json::Value| {
                v["position"]["x"]
                    .as_f64()
                    .unwrap_or(v["x"].as_f64().unwrap())
            };
            let cv = serde_json::to_value(&cfg).unwrap();
            let solids = cv["solidNodes"].as_array().unwrap();
            let nodes = cv["nodes"].as_array().unwrap();
            let wall_x: Vec<f64> = solids.iter().map(pos).collect();
            let fluid_x: Vec<f64> = nodes.iter().map(pos).collect();
            let wall_t: Vec<Vec<f64>> = solids
                .iter()
                .map(|s| {
                    res.solid_nodes.as_ref().unwrap()[s["id"].as_str().unwrap()]
                        .temperature
                        .clone()
                })
                .collect();
            let pr: Vec<Vec<f64>> = nodes
                .iter()
                .map(|x| res.nodes[x["id"].as_str().unwrap()].pressure.clone())
                .collect();
            let sat = |pp: f64| fluid.saturation_temperature(pp).unwrap_or(f64::NAN);
            let inlet_ref = if subcooled {
                p.subcooled_at_temperature.as_ref().unwrap().k
            } else {
                sat(p.driving_pressure.pa)
            };
            let input = ChilldownMetricInput {
                times_s: &res.times,
                wall_x_m: &wall_x,
                wall_traces_k: &wall_t,
                fluid_x_m: &fluid_x,
                pressure_traces_pa: &pr,
                inlet_liquid_temp_k: inlet_ref,
                saturation_temperature_k: &sat,
            };
            let sweep: Vec<ChilldownMetricResult> =
                predicted_chilldown_time_sweep(&input, &defs).expect("metric");
            let Some(ours) = sweep[0].time_s else {
                println!(
                    "| {g} | {n} | {psia} | {} | {} | **no-crossing** | — | — | {solve_s:.0} | {} |",
                    p.experimental_chilldown_time_s,
                    p.gfssp_predicted_chilldown_time_s,
                    res.converged
                );
                sens_rows.push(format!("| {g} | {n} | {psia} | — | — | — | — | — |"));
                continue;
            };
            let exp = p.experimental_chilldown_time_s;
            let our_err = ((ours - exp) / exp) * 100.0;
            let gf_err = ((p.gfssp_predicted_chilldown_time_s - exp) / exp) * 100.0;
            let sg = |x: f64| format!("{}{:.1}%", if x >= 0.0 { "+" } else { "" }, x);
            println!(
                "| {g} | {n} | {psia} | {exp} | {} | {ours:.1} | {} | {} | {solve_s:.0} | {} |",
                p.gfssp_predicted_chilldown_time_s,
                sg(our_err),
                sg(gf_err),
                res.converged
            );
            let f = |r: &ChilldownMetricResult| {
                r.time_s
                    .map(|t| format!("{t:.1}"))
                    .unwrap_or_else(|| "none".into())
            };
            sens_rows.push(format!(
                "| {g} | {n} | {psia} | {} | {} | {} | {} | {} |",
                f(&sweep[1]),
                f(&sweep[2]),
                f(&sweep[3]),
                f(&sweep[4]),
                f(&sweep[5])
            ));
        }
    }
    println!("\nDefinitional sensitivity (same solves; primary = Tsat_local+15 K @ station 4):\n");
    println!(
        "| group | N | P_drive (psia) | Tsat_l+5 | Tsat_l+30 | T_inlet+15 | fixed 100 K | station 3 |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for r in sens_rows {
        println!("{r}");
    }
}
