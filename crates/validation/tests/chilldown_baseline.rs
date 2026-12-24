//! The Stage-0 chilldown BASELINE against the NBS/GFSSP Table-6 LN₂ data,
//! computed the defensible way — station-4 knee (NBS-9264 definition), wall
//! traces interpolated in space to the true station coordinate, smooth
//! (linearly interpolated) threshold crossing, fixed time stepping,
//! `NBS_LINE_WALL_MODEL` + `NBS_LINE_FLOW_MODEL`.
//!
//! CI scale: ONE representative N = 3 case (saturated 74.97 psia).  The full
//! 4-case suite and the seven trusted trace runs are TS `describeSlow`
//! (RUN_SLOW=1) blocks, `#[ignore]`d here with the same marker.  Tolerances are
//! the TypeScript ones (wide regression bands, not accuracy claims).

mod support;

use std::sync::OnceLock;

use openflume_core::fluids::{FluidModelExt, RealFluid};
use openflume_core::schema::{NetworkConfig, Param, TransientResult};
use openflume_validation::chilldown_metric::{
    ChilldownMetricInput, ChilldownMetricResult, predicted_chilldown_time,
    predicted_chilldown_time_sweep,
};
use openflume_validation::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use openflume_validation::data::LiquidState;
use openflume_validation::nbs_chilldown::*;
use openflume_validation::nbs_initial_temperature::initial_wall_temperature_for_point;
use openflume_validation::nbs_trace_corpus::nbs_trusted_trace_runs;
use openflume_validation::station_interp::interpolate_trace_to_station;
use openflume_validation::trace_baseline::{
    CompareRunOptions, ModelWallHistory, compare_run_traces, solve_spec_for_run,
};
use serde_json::Value;
use support::{solve_transient, to_json};

const N: usize = 3;

fn nitrogen() -> &'static RealFluid {
    static F: OnceLock<RealFluid> = OnceLock::new();
    F.get_or_init(|| RealFluid::new("Nitrogen").unwrap())
}

struct Case {
    point: &'static ChilldownDataPoint,
    times: Vec<f64>,
    wall_x: Vec<f64>,
    wall_traces: Vec<Vec<f64>>,
    fluid_x: Vec<f64>,
    pressure_traces: Vec<Vec<f64>>,
    inlet_liquid_k: f64,
}

impl Case {
    fn metric(&self, def: &ChilldownTimeDefinition) -> ChilldownMetricResult {
        let sat = |p: f64| nitrogen().saturation_temperature(p).unwrap();
        predicted_chilldown_time(
            &ChilldownMetricInput {
                times_s: &self.times,
                wall_x_m: &self.wall_x,
                wall_traces_k: &self.wall_traces,
                fluid_x_m: &self.fluid_x,
                pressure_traces_pa: &self.pressure_traces,
                inlet_liquid_temp_k: self.inlet_liquid_k,
                saturation_temperature_k: &sat,
            },
            def,
        )
        .unwrap()
    }
}

fn assert_no_nan(res: &TransientResult) {
    for n in res.nodes.values() {
        assert!(!n.pressure.iter().any(|x| x.is_nan()));
        assert!(!n.temperature.iter().any(|x| x.is_nan()));
        assert!(!n.density.iter().any(|x| x.is_nan()));
    }
    for sn in res.solid_nodes.iter().flat_map(|m| m.values()) {
        assert!(!sn.temperature.iter().any(|x| x.is_nan()));
    }
    for b in res.branches.values() {
        assert!(!b.mdot.iter().any(|x| x.is_nan()));
    }
}

fn pos_x(v: &Value) -> f64 {
    v["position"]["x"]
        .as_f64()
        .unwrap_or_else(|| v["x"].as_f64().unwrap())
}

/// (wall x, wall traces, fluid x, fluid pressure traces)
type WallFluidGrid = (Vec<f64>, Vec<Vec<f64>>, Vec<f64>, Vec<Vec<f64>>);

fn wall_and_fluid(cfg: &NetworkConfig, res: &TransientResult) -> WallFluidGrid {
    let v = to_json(cfg);
    let solids = v["solidNodes"].as_array().unwrap();
    let nodes = v["nodes"].as_array().unwrap();
    (
        solids.iter().map(pos_x).collect(),
        solids
            .iter()
            .map(|s| {
                res.solid_nodes.as_ref().unwrap()[s["id"].as_str().unwrap()]
                    .temperature
                    .clone()
            })
            .collect(),
        nodes.iter().map(pos_x).collect(),
        nodes
            .iter()
            .map(|n| res.nodes[n["id"].as_str().unwrap()].pressure.clone())
            .collect(),
    )
}

fn run_case(point: &'static ChilldownDataPoint) -> (Case, TransientResult) {
    run_case_perturbed(point, 0.0)
}

/// `run_case` with every solid node started at T₀·(1 + eps), the fluid
/// untouched: the protocol of the checked-in perturbation study
/// (`examples/chill_sensitivity.rs`, docs/dev/verification-record.md, finding 1).
fn run_case_perturbed(point: &'static ChilldownDataPoint, eps: f64) -> (Case, TransientResult) {
    let subcooled = point.inlet_condition == InletCondition::Subcooled;
    let w = NBS_LINE_WALL_MODEL;
    let f = NBS_LINE_FLOW_MODEL;
    let cfg = build_chilldown_two_phase(&ChilldownOptions {
        segments: Some(N),
        length: Some(NBS_CHILLDOWN_RIG.length_m),
        driving_pressure: Some(point.driving_pressure.pa),
        outlet_pressure: Some(101325.0),
        inlet_temperature: if subcooled {
            point.subcooled_at_temperature.as_ref().map(|t| t.k)
        } else {
            None
        },
        end_node_layout: Some(w.end_node_layout),
        end_wall_lumping: Some(w.end_wall_lumping),
        wall_material: Some(w.wall_material),
        longitudinal_inertia: Some(f.longitudinal_inertia),
        inlet_restriction_k: Some(f.inlet_restriction_k),
        // The report's configuration: measured initial wall temperature of the
        // run, the fluid's fixed step, a horizon of three measured chilldown times.
        initial_temperature: Some(initial_wall_temperature_for_point(point).k),
        dt: Some(if point.fluid == ChilldownFluid::Lh2 {
            NBS_TIME_STEP_S.lh2
        } else {
            NBS_TIME_STEP_S.ln2
        }),
        end_time: Some(chilldown_horizon_s(point.experimental_chilldown_time_s)),
        time_stepping: Some("fixed"),
        ..Default::default()
    })
    .unwrap();
    let mut cfg = cfg;
    if eps != 0.0 {
        let t0 = initial_wall_temperature_for_point(point).k;
        for sn in cfg.solid_nodes.as_mut().unwrap() {
            sn.temperature = Param::Value(t0 * (1.0 + eps));
        }
    }
    let res = solve_transient(&cfg).unwrap();
    let (wall_x, wall_traces, fluid_x, pressure_traces) = wall_and_fluid(&cfg, &res);
    let inlet_liquid_k = if subcooled {
        point.subcooled_at_temperature.as_ref().unwrap().k
    } else {
        nitrogen()
            .saturation_temperature(point.driving_pressure.pa)
            .unwrap()
    };
    let case = Case {
        point,
        times: res.times.clone(),
        wall_x,
        wall_traces,
        fluid_x,
        pressure_traces,
        inlet_liquid_k,
    };
    (case, res)
}

fn point(fluid: ChilldownFluid, cond: InletCondition, id: &str) -> &'static ChilldownDataPoint {
    get_chilldown_points(fluid, cond)
        .into_iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("{id}"))
}

fn ci_case() -> &'static (Case, TransientResult) {
    static C: OnceLock<(Case, TransientResult)> = OnceLock::new();
    C.get_or_init(|| {
        run_case(point(
            ChilldownFluid::Ln2,
            InletCondition::Saturated,
            "satLN2-P74.97",
        ))
    })
}

/// 3 saturated (61.74 / 74.97 / 86.73 psia) + the matched subcooled 74.97 case.
fn full_suite() -> &'static Vec<(Case, TransientResult)> {
    static C: OnceLock<Vec<(Case, TransientResult)>> = OnceLock::new();
    C.get_or_init(|| {
        let mut pts: Vec<&'static ChilldownDataPoint> =
            get_chilldown_points(ChilldownFluid::Ln2, InletCondition::Saturated);
        pts.push(point(
            ChilldownFluid::Ln2,
            InletCondition::Subcooled,
            "subLN2-P74.97",
        ));
        pts.into_iter().map(run_case).collect()
    })
}

fn bracket_check(c: &Case, m: &ChilldownMetricResult) {
    let trace = interpolate_trace_to_station(&c.wall_x, &c.wall_traces, m.station_x_m).unwrap();
    let naive = trace
        .iter()
        .position(|&v| v < m.threshold_k)
        .expect("naive crossing");
    assert!(naive > 0);
    let t = m.time_s.unwrap();
    assert!(t > c.times[naive - 1]);
    assert!(t <= c.times[naive]);
    // strictly inside the bracket — not glued to a sample boundary like the
    // piecewise-constant version
    assert!(t < c.times[naive]);
}

mod ci_representative_case_n_3_sat_74_97_psia {
    use super::*;

    #[test]
    fn converges_with_no_nan_and_was_not_timeout_aborted() {
        let (_, res) = ci_case();
        assert!(!res.aborted.unwrap_or(false));
        assert!(res.converged);
        assert_no_nan(res);
    }

    #[test]
    fn station_4_chilldown_time_sits_inside_the_wide_band() {
        let (c, _) = ci_case();
        let m = c.metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION);
        let t = m.time_s.expect("crossing");
        let exp = c.point.experimental_chilldown_time_s;
        println!(
            "CI baseline: sat 74.97 psia | exp={exp}s | GFSSP={}s | ours={t:.1}s ({:.1}%)",
            c.point.gfssp_predicted_chilldown_time_s,
            (t - exp) / exp * 100.0
        );
        // Wide band: catches gross regressions (no crossing, factor-2 drift).
        // TS measured 129.4 s; exp 150 s.
        assert!(t > exp * 0.5);
        assert!(t < exp * 1.6);
    }

    #[test]
    fn smooth_crossing_brackets_the_naive_first_below_time_on_real_traces() {
        let (c, _) = ci_case();
        bracket_check(c, &c.metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION));
    }
}

mod nbs_table_6_chilldown_baseline_full_4_case_suite {
    use super::*;

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1), 4 N=3 real-fluid solves"]
    fn all_cases_complete_with_no_nan_and_only_the_flagged_case_does_not_converge() {
        let cases = full_suite();
        assert_eq!(cases.len(), 4);
        for (c, res) in cases {
            assert!(!res.aborted.unwrap_or(false));
            assert_no_nan(res);
            // subLN2-P74.97 has steps at the dome edge where the fluid
            // balances and the walls do not settle together (#89); the
            // chilldown report flags its row as not converged.  On the
            // subcooled LN₂ runs those steps miss tens of W to tens of kW at
            // every tolerance from 1e-5 to 1e-12 and relaxation from 0.3 to
            // 0.9: no fixed point (docs/solver-convergence.md §3.5).  The
            // saturated cases converge.
            assert_eq!(
                res.converged,
                c.point.id != "subLN2-P74.97",
                "{}",
                c.point.id
            );
        }
    }

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1)"]
    fn baseline_table_saturated_ln2_vs_experiment_vs_gfssp_published_prediction() {
        let mut errs = vec![];
        println!("BASELINE (N=3, station-4 knee, Tsat_local+15 K):");
        for (c, _) in &full_suite()[..3] {
            let m = c.metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION);
            let t = m.time_s.expect("crossing");
            let exp = c.point.experimental_chilldown_time_s;
            let our_err = (t - exp) / exp * 100.0;
            errs.push(our_err.abs());
            println!(
                "  P={} psia | exp={exp}s | ours={t:.1}s ({our_err:+.1}%) | thresh={:.1}K",
                c.point.driving_pressure.psia, m.threshold_k
            );
            // Wide band per case (gross regressions only).
            assert!(t > exp * 0.5);
            assert!(t < exp * 1.6);
        }
        // TS measured N=3 mean |err| = 7.8 %; the 25 % sentinel guards regressions.
        let mean = errs.iter().sum::<f64>() / errs.len() as f64;
        println!("  mean |our err| = {mean:.1}%");
        assert!(mean < 25.0);
    }

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1)"]
    fn physics_chilldown_time_strictly_decreases_with_driving_pressure() {
        let times: Vec<f64> = full_suite()[..3]
            .iter()
            .map(|(c, _)| c.metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION).time_s.unwrap())
            .collect();
        for i in 1..times.len() {
            assert!(times[i] < times[i - 1], "{times:?}");
        }
    }

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1) + 10 perturbed N=3 solves (ensemble gate)"]
    fn subcooled_74_97_psia_finite_inside_the_wide_band_the_measured_ordering_is_a_known_deficiency()
     {
        // cases: [sat 61.74, sat 74.97, sat 86.73, sub 74.97] — matched pair is 1 vs 3.
        let cases = full_suite();
        let sat = cases[1]
            .0
            .metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION)
            .time_s
            .unwrap();
        let sub = cases[3]
            .0
            .metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION)
            .time_s
            .unwrap();
        assert_eq!(
            cases[1].0.point.driving_pressure.psia,
            cases[3].0.point.driving_pressure.psia
        );
        println!("74.97 psia: saturated={sat:.1}s subcooled={sub:.1}s");
        // The measurement is sub 100 s < sat 150 s (GFSSP: 100 s < 160 s); this
        // N = 3 model's subcooled time is LONGER than its saturated one (149.6 s
        // against 129.4 s, a documented deficiency: the outlet wall sits on a
        // Miropolskii shelf at near-zero quality), so the ordering is not
        // asserted; the gate keeps the subcooled time inside the same wide
        // regression band as the saturated ones, 0.5–1.6 × the measured 100 s.
        //
        // That band is a statement about the model's chilldown time.  For this
        // row the model's chilldown time is not one number: the knee is
        // numerically chaotic (docs/dev/verification-record.md, finding 1; chilldown report,
        // "Numerical reproducibility of the subcooled-LN₂ rows").  A relative
        // perturbation of 1e-15…1e-4 of the initial wall temperature moves it
        // over 144.9–187.9 s, and 12 of 71 TypeScript and 9 of 71 Rust solves
        // of the checked-in study are ≥ 160 s (medians 149.1 s both;
        // `tests/chill_sensitivity_ensemble.rs`).  A single solve against
        // 160 s therefore fails on about one platform/build in seven with no
        // change in the physics.  The gate is applied to what is
        // reproducible:
        let exp = cases[3].0.point.experimental_chilldown_time_s;
        //
        // 1. The unperturbed solve has a finite knee, above the band's lower
        //    edge (unchanged), and inside the checked-in ensemble envelope of
        //    this row (TS + Rust, 142 solves) widened by the 1 s noise margin
        //    of the report check: a solve outside it means the distribution
        //    itself moved, which is a regression to investigate.
        let band = openflume_validation::reports::chilldown_check::SUBCOOLED_LN2_N3_ENSEMBLE
            .iter()
            .find(|b| b.row == "subLN2-P74.97")
            .unwrap();
        let margin = openflume_validation::reports::chilldown_check::ENVELOPE_MARGIN_S;
        assert!(sub.is_finite());
        assert!(sub > exp * 0.5);
        assert!(
            sub >= band.min_s - margin && sub <= band.max_s + margin,
            "{sub} outside the ensemble envelope [{}, {}] ± {margin} s",
            band.min_s,
            band.max_s
        );
        // 2. The original band, 0.5–1.6 × measured, holds for the model's
        //    chilldown time as an ensemble: ten perturbed solves (the study's
        //    protocol, ε = ±1e-15, ±1e-13, ±1e-11, ±1e-9, ±1e-7) plus the
        //    unperturbed one, every knee finite and above 0.5 × measured, and
        //    the median below 1.6 × measured.  With the study's 13–15 % chance
        //    of a single draw ≥ 160 s (9/71 Rust, 12/71 TS), the median of 11
        //    exceeds it with probability 0.1–0.3 % (binomial, ≥ 6 of 11)
        //    unless the distribution moves.
        let pt = cases[3].0.point;
        let eps = [
            1e-15, -1e-15, 1e-13, -1e-13, 1e-11, -1e-11, 1e-9, -1e-9, 1e-7, -1e-7,
        ];
        let mut knees: Vec<f64> = std::thread::scope(|s| {
            let hs: Vec<_> = eps
                .iter()
                .map(|&e| {
                    s.spawn(move || {
                        let (c, res) = run_case_perturbed(pt, e);
                        assert!(!res.aborted.unwrap_or(false));
                        assert_no_nan(&res);
                        c.metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION)
                            .time_s
                            .expect("perturbed solve has a knee")
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        knees.push(sub);
        knees.sort_by(f64::total_cmp);
        let median = knees[knees.len() / 2];
        println!("74.97 psia subcooled ensemble knees [s]: {knees:.1?}; median {median:.1}");
        for &k in &knees {
            assert!(k.is_finite() && k > exp * 0.5, "{k}");
        }
        assert!(median < exp * 1.6, "median {median} ≥ {}", exp * 1.6);
    }

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1)"]
    fn smooth_crossing_brackets_the_naive_first_below_time_on_real_traces() {
        let c = &full_suite()[1].0; // sat 74.97
        bracket_check(c, &c.metric(&DEFAULT_CHILLDOWN_TIME_DEFINITION));
    }

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1)"]
    fn definitional_sensitivity_is_computed_and_reported_not_hidden() {
        let defs = [
            ChilldownTimeDefinition {
                station: Station::S4,
                threshold: ChilldownThreshold::AboveLocalTsat { margin_k: 15.0 },
            },
            ChilldownTimeDefinition {
                station: Station::S4,
                threshold: ChilldownThreshold::AboveLocalTsat { margin_k: 30.0 },
            },
            ChilldownTimeDefinition {
                station: Station::S4,
                threshold: ChilldownThreshold::AboveInletLiquid { margin_k: 15.0 },
            },
            ChilldownTimeDefinition {
                station: Station::S4,
                threshold: ChilldownThreshold::Fixed { value_k: 100.0 },
            },
            ChilldownTimeDefinition {
                station: Station::S3,
                threshold: ChilldownThreshold::AboveLocalTsat { margin_k: 15.0 },
            },
        ];
        for (c, _) in &full_suite()[..3] {
            let sat = |p: f64| nitrogen().saturation_temperature(p).unwrap();
            let r = predicted_chilldown_time_sweep(
                &ChilldownMetricInput {
                    times_s: &c.times,
                    wall_x_m: &c.wall_x,
                    wall_traces_k: &c.wall_traces,
                    fluid_x_m: &c.fluid_x,
                    pressure_traces_pa: &c.pressure_traces,
                    inlet_liquid_temp_k: c.inlet_liquid_k,
                    saturation_temperature_k: &sat,
                },
                &defs,
            )
            .unwrap();
            println!(
                "P={}: {:?}",
                c.point.driving_pressure.psia,
                r.iter().map(|x| x.time_s).collect::<Vec<_>>()
            );
            for x in r {
                if let Some(t) = x.time_s {
                    assert!(t > 0.0);
                }
            }
        }
    }
}

// Trace baseline (`trace_baseline`): the seven trusted NBS-9264 runs solved with
// TRACE_BASELINE_SOLVE_PLAN, as rendered by the chilldown report.  Model-error
// values are reported, not pinned; this gate pins that the quoted solves
// converge and produce a comparable trace at every station.
mod nbs_9264_trusted_trace_runs_planned_solves {
    use super::*;

    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1), seven trusted-run solves"]
    fn all_seven_trusted_runs_complete_and_overlap_the_digitized_record_at_every_station() {
        let runs = nbs_trusted_trace_runs();
        assert_eq!(runs.len(), 7);
        for run in runs {
            let spec = solve_spec_for_run(&run.run_id).unwrap();
            let w = NBS_LINE_WALL_MODEL;
            let f = NBS_LINE_FLOW_MODEL;
            let cfg = build_chilldown_two_phase(&ChilldownOptions {
                segments: Some(spec.segments as usize),
                length: Some(NBS_CHILLDOWN_RIG.length_m),
                driving_pressure: Some(run.driving_pressure.pa),
                outlet_pressure: Some(101325.0),
                fluid_name: Some(spec.fluid_name.into()),
                inlet_temperature: if run.inlet_condition == LiquidState::Subcooled {
                    Some(run.inlet_liquid_temp_k)
                } else {
                    None
                },
                end_node_layout: Some(w.end_node_layout),
                end_wall_lumping: Some(w.end_wall_lumping),
                wall_material: Some(w.wall_material),
                longitudinal_inertia: Some(f.longitudinal_inertia),
                inlet_restriction_k: Some(f.inlet_restriction_k),
                dt: Some(spec.dt_s),
                end_time: Some(spec.end_time_s),
                time_stepping: Some("fixed"),
                ..Default::default()
            })
            .unwrap();
            let res = solve_transient(&cfg).unwrap();
            // Figs. 13 and 14 (subLN2-P61.74 and -P86.73, rows the chilldown
            // report flags) have dome-edge steps where the fluid balances and
            // the walls do not settle together (#89).  Swept over tolerance
            // 1e-5 to 1e-12 and relaxation 0.3 to 0.9 they never converge: the
            // best outer iterates of the failing steps leave up to 45 kW
            // (Fig. 13) and 55 kW (Fig. 14) outside the fluid balances, up
            // to 4–5 times the tie heat, and most fail the watt bar
            // (tol·1e7 W) as well as the fraction.  No fixed point; 0.5.2
            // certified the same steps with up to 3.3 kW and 44 kW missed.
            let flagged = matches!(run.run_id.as_str(), "nbs9264-fig13" | "nbs9264-fig14");
            assert_eq!(res.converged, !flagged, "{}", run.run_id);
            assert!(!res.aborted.unwrap_or(false), "{}", run.run_id);
            assert_no_nan(&res);
            let (wall_x, wall_traces, _, _) = wall_and_fluid(&cfg, &res);
            let model = ModelWallHistory {
                times_s: res.times.clone(),
                wall_x_m: wall_x,
                wall_traces_k: wall_traces,
                fluid_x_m: None,
                pressure_traces_pa: None,
            };
            let cmp = compare_run_traces(run, &model, &CompareRunOptions::default()).unwrap();
            for s in &cmp.stations {
                assert!(s.metrics.n_samples > 0, "{}", run.run_id);
                assert!(
                    s.metrics.rmse_k.is_some_and(|r| r.is_finite()),
                    "{}",
                    run.run_id
                );
            }
        }
    }
}
