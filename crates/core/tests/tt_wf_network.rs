//! Scientific tier: TT-WF (two-temperature / wetted-fraction) chilldown closure
//! — NETWORK-level integration tests of the solver/conductor lifecycle
//! contract:
//!
//!  1. ACCEPTED-STEP IMMUTABILITY — an adaptive run with rejected step-doubling
//!     trials: the recorded fWet/latch history is replayed by re-evaluating the
//!     pure closure once per accepted step from the recorded accepted states;
//!     the latch-transition counters equal the transitions in the history.
//!  2. ENERGY CONSERVATION — global fluid+solid audit from the recorded series
//!     (not solver residuals), plus a per-conductor wall-energy audit.
//!  3. FRONT ORDERING / MORPHOLOGY — warm line, cold saturated-liquid inlet:
//!     latch set and fWet progression ordered inlet → outlet; a Darr–Hartwig
//!     run on the same network is a QUALITATIVE ordering comparison only.
//!  4. HYSTERESIS AT NETWORK SCALE — warm/cold/warm inlet cycle: exactly one
//!     latch set and one clear, no per-iteration chatter.
//!  5. BACKWARD COMPATIBILITY, 6. DIAGNOSTICS.
//!
//! Fixture: LH2 (para-hydrogen) line, D = 1.02 cm, P_in = 2.5 bar saturated
//! liquid, P_out = 2.0 bar warm vapor, thin-wall copper tube (OD 12.7 mm),
//! 1 m segments.

mod support;

use std::collections::HashMap;

use openflume_core::correlations::{TtWfHeatFluxArgs, tt_wf_heat_flux};
use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
use openflume_core::schema::{NetworkConfig, TransientResult, TtWfRegime};
use openflume_core::solver::safe_props::clamp_to_valid_ph_for;
use openflume_core::tt_wf::{TtWfState, TtWfWallContext};
use serde_json::{Value, json};
use support::corr::live;
use support::solve::{cfg, transient};

const D: f64 = 0.0102; // m, D-H tube ID
const OD: f64 = 0.0127; // m, thin-wall tube
const RHO_CU: f64 = 8960.0;
const CP_CU: f64 = 385.0; // constant cp
const SEG_L: f64 = 1.0; // m per axial segment
const P_IN: f64 = 2.5e5;
const P_OUT: f64 = 2e5;
const T_WALL0: f64 = 300.0;

fn a_fluid() -> f64 {
    (std::f64::consts::PI / 4.0) * D * D
}
fn a_metal() -> f64 {
    (std::f64::consts::PI / 4.0) * (OD * OD - D * D)
}
fn m_seg() -> f64 {
    RHO_CU * a_metal() * SEG_L // wall mass per segment [kg]
}
fn vol() -> f64 {
    a_fluid() * SEG_L // fluid volume per internal node [m³]
}

#[derive(Default)]
struct Line {
    n_seg: usize,
    /// "ttWf" (default), "darrHartwig" or "miropolskii".
    model: Option<&'static str>,
    end_time: f64,
    dt: Option<f64>,
    /// (dtInitial, dtMin, dtMax, relTol)
    adaptive: Option<(f64, f64, f64, f64)>,
    inlet_schedule: Option<Vec<[f64; 2]>>,
    wall_t0: Option<f64>,
}

fn build_line(o: Line) -> (NetworkConfig, Value) {
    let n = o.n_seg;
    let mut inlet =
        json!({ "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "quality": 0 });
    if let Some(s) = &o.inlet_schedule {
        inlet.as_object_mut().unwrap().remove("quality");
        inlet["temperature"] = json!(s[0][1]);
        inlet["temperatureSchedule"] = json!(s);
    }
    let mut nodes = vec![inlet];
    let mut solids = Vec::new();
    for i in 1..=n {
        let p0 = P_IN - ((P_IN - P_OUT) * i as f64) / (n + 1) as f64;
        // Saturated-VAPOR initial line: keeps the t = 0 state off the hot wall /
        // hot vapor overlap (the documented negative-h_eff sliver).
        nodes.push(
            json!({ "id": format!("f{i}"), "type": "internal", "x": i as f64 * SEG_L, "y": 0,
            "pressure": p0, "quality": 1, "volume": vol() }),
        );
        solids.push(
            json!({ "id": format!("s{i}"), "type": "solid", "x": i as f64 * SEG_L, "y": 1,
            "temperature": o.wall_t0.unwrap_or(T_WALL0), "mass": m_seg(), "cp": CP_CU }),
        );
    }
    nodes.push(json!({ "id": format!("f{}", n + 1), "type": "boundary", "x": (n + 1) as f64 * SEG_L, "y": 0,
        "pressure": P_OUT, "temperature": 300 }));
    let model = o.model.unwrap_or("ttWf");
    let conductors: Vec<Value> = (1..=n)
        .map(|i| {
            let corr = if model == "ttWf" {
                json!({ "model": model, "diameter": D, "axialPosition": i as f64 * SEG_L, "segmentLength": SEG_L })
            } else {
                json!({ "model": model, "diameter": D, "axialPosition": i as f64 * SEG_L })
            };
            json!({ "id": format!("conv{i}"), "from": format!("f{i}"), "to": format!("s{i}"),
                "type": { "kind": "convection", "area": std::f64::consts::PI * D * SEG_L, "correlation": corr } })
        })
        .collect();
    let branches: Vec<Value> = (0..=n)
        .map(|i| {
            json!({ "id": format!("pipe{i}"), "from": format!("f{i}"), "to": format!("f{}", i + 1),
            "component": { "type": "pipe", "length": SEG_L, "diameter": D, "roughness": 1.5e-6 } })
        })
        .collect();
    let settings = match o.adaptive {
        Some((dt_initial, dt_min, dt_max, rel_tol)) => {
            json!({ "mode": "transient", "tolerance": 1e-6, "maxIterations": 100,
            "relaxation": 0.8, "endTime": o.end_time, "timeStepping": "adaptive",
            "adaptive": { "dtInitial": dt_initial, "dtMin": dt_min, "dtMax": dt_max, "relTol": rel_tol } })
        }
        None => {
            json!({ "mode": "transient", "tolerance": 1e-6, "maxIterations": 100, "relaxation": 0.8,
            "endTime": o.end_time, "dt": o.dt.unwrap_or(0.25), "timeStepping": "fixed" })
        }
    };
    let doc = json!({
        "meta": { "name": format!("ttwf-net-{model}-{n}"), "version": 2 },
        "settings": settings,
        "fluid": { "model": "realFluid", "params": { "fluidName": "ParaHydrogen" } },
        "nodes": nodes, "solidNodes": solids, "conductors": conductors, "branches": branches
    });
    (cfg(doc.clone()), doc)
}

/// First time a predicate holds on a recorded series.
fn first_time<T: Copy>(times: &[f64], series: &[T], pred: impl Fn(T) -> bool) -> Option<f64> {
    times
        .iter()
        .zip(series)
        .find(|(_, v)| pred(**v))
        .map(|(t, _)| *t)
}

/// Count false→true (`set`) or true→false (`clear`) transitions.
fn count_transitions(series: &[bool], set: bool) -> usize {
    series
        .windows(2)
        .filter(|w| if set { !w[0] && w[1] } else { w[0] && !w[1] })
        .count()
}

fn recorded_latch_transitions(res: &TransientResult) -> (usize, usize) {
    let tt = res.tt_wf.as_ref().expect("ttWf histories");
    tt.values().fold((0, 0), |(s, c), h| {
        (
            s + count_transitions(&h.rewet_latched, true),
            c + count_transitions(&h.rewet_latched, false),
        )
    })
}

/* ======= 1–3, 6. Fixed-step 3-segment chilldown line ======= */

mod fixed_step_3_segment_lh2_chilldown_line {
    use super::*;
    use std::sync::OnceLock;

    const N: usize = 3;

    struct Run {
        res: TransientResult,
    }

    fn run() -> &'static Run {
        static RUN: OnceLock<Run> = OnceLock::new();
        RUN.get_or_init(|| {
            let (c, _) = build_line(Line {
                n_seg: N,
                end_time: 12.0,
                dt: Some(0.25),
                ..Default::default()
            });
            Run { res: transient(&c) }
        })
    }

    // Diagnostics are thread-local, so the counters test runs its own solve on
    // its own thread; the other cases share one cached run.
    #[test]
    fn converges_with_clean_diagnostics() {
        reset_solver_diagnostics();
        let (c, _) = build_line(Line {
            n_seg: N,
            end_time: 12.0,
            dt: Some(0.25),
            ..Default::default()
        });
        let res = transient(&c);
        let diag = get_solver_diagnostics();
        assert!(res.converged);
        assert_eq!(diag.tt_wf.invalid_input_count, 0);
        assert_eq!(diag.tt_wf.not_integrated_count, 0); // legacy Phase-1 guard, must stay 0
        assert_eq!(diag.tt_wf.latch_clear_count, 0); // no drying in a monotone chilldown
        assert_eq!(diag.tt_wf.latch_set_count, N as u64); // one latch set per conductor
        assert!(diag.tt_wf.f_wet_clamp_count <= N as u64); // one clamp per front arrival at f = 1
        assert_eq!(diag.state_ph_fallback_count.last_resort, 0);
        assert_eq!(diag.darr_hartwig.property_failure_count, 0);
        assert_eq!(diag.darr_hartwig.missing_wall_temp_count, 0);
        // No h-floor clamp: the cold-vapor initial line keeps the signed h_eff
        // off the documented negative-h_eff sliver.
        assert_eq!(diag.h_floor_clamp_count, 0);
    }

    #[test]
    fn initializes_warm_dry_walls_unwetted_at_t_0() {
        let res = &run().res;
        for i in 1..=N {
            let h = &res.tt_wf.as_ref().unwrap()[format!("conv{i}").as_str()];
            // 300 K wall ≫ T_wet ≈ 32.5 K: unlatched, fWet = 0.
            assert!(!h.rewet_latched[0]);
            assert_eq!(h.f_wet[0], 0.0);
        }
    }

    #[test]
    fn closes_the_global_fluid_solid_energy_balance_independent_audit() {
        let res = &run().res;
        let n_t = res.times.len();
        // Stored energy from the recorded series ONLY:
        //   fluid U = Σ V·(ρh − P);  solid H = Σ m·cp·T (constant-cp wall).
        let e_fluid = |k: usize| -> f64 {
            (1..=N)
                .map(|i| {
                    let nd = &res.nodes[format!("f{i}").as_str()];
                    vol()
                        * (nd.density[k] * nd.properties.enthalpy.as_ref().unwrap()[k]
                            - nd.pressure[k])
                })
                .sum()
        };
        let e_solid = |k: usize| -> f64 {
            (1..=N)
                .map(|i| {
                    m_seg()
                        * CP_CU
                        * res.solid_nodes.as_ref().unwrap()[format!("s{i}").as_str()].temperature[k]
                })
                .sum()
        };
        let h_b = |id: &str, k: usize| res.nodes[id].properties.enthalpy.as_ref().unwrap()[k];
        // Boundary enthalpy flux INTO the domain (upwind convention).
        let flux_into = |k: usize| -> f64 {
            let m0 = res.branches["pipe0"].mdot[k];
            let m_n = res.branches[format!("pipe{N}").as_str()].mdot[k];
            let in0 = m0
                * if m0 >= 0.0 {
                    h_b("f0", k)
                } else {
                    h_b("f1", k)
                };
            let out_n = m_n
                * if m_n >= 0.0 {
                    h_b(&format!("f{N}"), k)
                } else {
                    h_b(&format!("f{}", N + 1), k)
                };
            in0 - out_n
        };
        // Implicit-Euler-consistent quadrature (right rectangle): the solver's
        // per-step balance is exactly ΔE = Φ(t_{k+1})·dt.
        let integ: f64 = (0..n_t - 1)
            .map(|k| flux_into(k + 1) * (res.times[k + 1] - res.times[k]))
            .sum();
        let d_stored = e_fluid(n_t - 1) - e_fluid(0) + (e_solid(n_t - 1) - e_solid(0));
        let scale = (e_solid(n_t - 1) - e_solid(0))
            .abs()
            .max(integ.abs())
            .max(1.0);
        let rel = (d_stored - integ).abs() / scale;
        // TS measured 1.4e-4 (≈19 J on a 129 kJ scale — the ~1-W-class per-step
        // Newton residual floor); 1e-3 gives 7× margin.
        assert!(rel < 1e-3, "{rel}");
    }

    #[test]
    fn closes_the_local_per_conductor_wall_energy_balance() {
        let res = &run().res;
        let n_t = res.times.len();
        for i in 1..=N {
            // The wall has no conduction neighbours or heatInput: m·cp·ΔT = ∫Q dt
            // with the implicit (end-of-step) Q.
            let heat = &res.conductors.as_ref().unwrap()[format!("conv{i}").as_str()].heat_rate;
            let q_int: f64 = (0..n_t - 1)
                .map(|k| heat[k + 1] * (res.times[k + 1] - res.times[k]))
                .sum();
            let t = &res.solid_nodes.as_ref().unwrap()[format!("s{i}").as_str()].temperature;
            let d_w = m_seg() * CP_CU * (t[n_t - 1] - t[0]);
            // TS measured ≤ 2.4e-3 (one-outer-iteration lag of the recorded h-map).
            assert!((d_w - q_int).abs() / d_w.abs().max(1.0) < 1e-2, "conv{i}");
        }
    }

    #[test]
    fn orders_the_rewet_front_inlet_to_outlet() {
        let res = &run().res;
        let (mut t_set, mut t_half) = (Vec::new(), Vec::new());
        for i in 1..=N {
            let h = &res.tt_wf.as_ref().unwrap()[format!("conv{i}").as_str()];
            assert!(h.f_wet.iter().all(|f| (0.0..=1.0).contains(f)));
            let ts = first_time(&res.times, &h.rewet_latched, |v| v)
                .unwrap_or_else(|| panic!("conv{i} latch never set"));
            let th = first_time(&res.times, &h.f_wet, |v| v >= 0.5)
                .unwrap_or_else(|| panic!("conv{i} front never arrived"));
            t_set.push(ts);
            t_half.push(th);
            assert!(*h.f_wet.last().unwrap() >= 0.99); // fully wetted by the end of the run
            // Monotone non-decreasing while latched (no dewet in chilldown).
            for k in 1..h.f_wet.len() {
                if h.rewet_latched[k - 1] {
                    assert!(h.f_wet[k] >= h.f_wet[k - 1]);
                }
            }
        }
        // No station pre-wets before its upstream neighbour.
        for i in 1..N {
            assert!(t_set[i] >= t_set[i - 1]);
            assert!(t_half[i] >= t_half[i - 1]);
        }
        // The ordering is RESOLVED, not degenerate-simultaneous.
        assert!(t_set[N - 1] - t_set[0] >= 2.0 * 0.25);
        assert!(t_half[N - 1] - t_half[0] >= 2.0 * 0.25);
        // Regime labels pass through FB → (TB) → NB(/DB).
        let regimes = &res.tt_wf.as_ref().unwrap()["conv1"].regime;
        assert_eq!(regimes[0], TtWfRegime::Fb); // hot dry wall at t = 0
        assert!(regimes.contains(&TtWfRegime::Nb));
        assert!([TtWfRegime::Db, TtWfRegime::Nb].contains(regimes.last().unwrap()));
    }
}

/* ======= TT-WF vs Darr–Hartwig: structural ordering only ======= */

#[test]
fn d_h_also_cools_the_wall_fronts_inlet_to_outlet_no_magnitude_claims() {
    const N: usize = 3;
    let (c, _) = build_line(Line {
        n_seg: N,
        model: Some("darrHartwig"),
        end_time: 12.0,
        dt: Some(0.25),
        ..Default::default()
    });
    let dh = transient(&c);
    assert!(dh.converged);
    // D-H carries no recorded latch series; use the wall-temperature 40 K
    // crossing as the structural observable (TS measured 7.50 / 8.25 / 8.75 s).
    let t40: Vec<f64> = (1..=N)
        .map(|i| {
            first_time(
                &dh.times,
                &dh.solid_nodes.as_ref().unwrap()[format!("s{i}").as_str()].temperature,
                |v| v <= 40.0,
            )
            .unwrap_or_else(|| panic!("s{i} never crossed 40 K"))
        })
        .collect();
    for i in 1..N {
        assert!(t40[i] >= t40[i - 1]);
    }
}

/* ======= C.1 — accepted-step immutability under adaptive rejections ======= */

mod adaptive_run_with_rejected_trials {
    use super::*;

    const N: usize = 3;

    fn run() -> (
        Value,
        TransientResult,
        openflume_core::diagnostics::SolverDiagnostics,
    ) {
        reset_solver_diagnostics();
        let (c, doc) = build_line(Line {
            n_seg: N,
            end_time: 11.0,
            adaptive: Some((0.25, 0.05, 1.0, 1e-3)),
            ..Default::default()
        });
        let res = transient(&c);
        (doc, res, get_solver_diagnostics())
    }

    #[test]
    fn produces_at_least_one_rejected_trial_precondition_of_this_test() {
        let (_, res, diag) = run();
        assert!(res.converged);
        assert!(res.stats.as_ref().unwrap().rejected_steps >= 1);
        assert_eq!(diag.tt_wf.invalid_input_count, 0);
        assert_eq!(diag.state_ph_fallback_count.last_resort, 0);
    }

    #[test]
    fn histories_align_1_1_with_accepted_times() {
        let (_, res, _) = run();
        for h in res.tt_wf.as_ref().unwrap().values() {
            assert_eq!(h.f_wet.len(), res.times.len());
            assert_eq!(h.rewet_latched.len(), res.times.len());
            assert_eq!(h.regime.len(), res.times.len());
        }
    }

    /// Replay: for each conductor and each accepted step k → k+1, re-evaluate
    /// the PURE closure with the recorded accepted state at k, the recorded
    /// local inputs at k+1 and the accepted dt.  The commit performs the same
    /// deterministic evaluation; a rejected trial or Newton-iteration commit
    /// would desynchronize the state.
    #[test]
    fn every_recorded_f_wet_latch_is_exactly_the_one_step_commit_replay() {
        let (doc, res, _) = run();
        let fluid = live("ParaHydrogen");
        let real = &*fluid;
        let wall_enthalpy = |t: f64| CP_CU * t;
        let tt = res.tt_wf.as_ref().unwrap();
        // axial coordinate / fluid node per conductor id
        let mut z_of: HashMap<String, f64> = HashMap::new();
        let mut fluid_node: HashMap<String, String> = HashMap::new();
        let mut wall_node: HashMap<String, String> = HashMap::new();
        for cd in doc["conductors"].as_array().unwrap() {
            let id = cd["id"].as_str().unwrap().to_string();
            z_of.insert(
                id.clone(),
                cd["type"]["correlation"]["axialPosition"]
                    .as_f64()
                    .unwrap_or(0.0),
            );
            fluid_node.insert(id.clone(), cd["from"].as_str().unwrap().to_string());
            wall_node.insert(id, cd["to"].as_str().unwrap().to_string());
        }
        let n_t = res.times.len();
        let mut checked = 0;
        for (id, hist) in tt {
            let (fid, wid) = (&fluid_node[id.as_str()], &wall_node[id.as_str()]);
            for k in 0..n_t - 1 {
                // L from the START-of-step accepted latches (frozen step semantics).
                let zq_f = tt
                    .iter()
                    .filter(|(_, oh)| oh.rewet_latched[k])
                    .map(|(oid, _)| z_of[oid.as_str()])
                    .fold(f64::NEG_INFINITY, f64::max);
                let z = z_of[id.as_str()];
                let l = if zq_f > f64::NEG_INFINITY {
                    z - zq_f
                } else {
                    z
                };
                let nd = &res.nodes[fid.as_str()];
                let p = nd.pressure[k + 1];
                let h_node = clamp_to_valid_ph_for(
                    &*fluid,
                    p,
                    nd.properties.enthalpy.as_ref().unwrap()[k + 1],
                )
                .1;
                let t_node = nd.temperature[k + 1];
                let tw = res.solid_nodes.as_ref().unwrap()[wid.as_str()].temperature[k + 1];
                // Documented G convention: ½·Σ|ṁ| over attached branches / flow area.
                let i: usize = fid[1..].parse().unwrap();
                let g = (0.5
                    * (res.branches[format!("pipe{}", i - 1).as_str()].mdot[k + 1].abs()
                        + res.branches[format!("pipe{i}").as_str()].mdot[k + 1].abs()))
                    / a_fluid();
                let dt = res.times[k + 1] - res.times[k];
                let out = tt_wf_heat_flux(
                    real,
                    &TtWfHeatFluxArgs {
                        p,
                        h_node,
                        t_node,
                        tw,
                        g,
                        d: D,
                        l,
                        inlet_liquid_reynolds: None,
                        segment_length: SEG_L,
                        wall: TtWfWallContext {
                            mass_per_length: m_seg() / SEG_L,
                            enthalpy: &wall_enthalpy,
                        },
                        state: TtWfState {
                            f_wet: hist.f_wet[k],
                            rewet_latched: hist.rewet_latched[k],
                        },
                        params: None,
                        dt,
                    },
                );
                let r = out.unwrap_or_else(|e| {
                    panic!("replay failed for {id} at step {}: {}", k + 1, e.reason)
                });
                // The latch must be EXACT.  fWet must match to 1e-9: the only
                // replay/production divergence is dt (≤ 1 ulp: fl(t_k + d) − t_k).
                assert!(
                    (r.proposed_state.f_wet - hist.f_wet[k + 1]).abs() <= 1e-9,
                    "{id} step {}",
                    k + 1
                );
                assert_eq!(
                    r.proposed_state.rewet_latched,
                    hist.rewet_latched[k + 1],
                    "{id} step {}",
                    k + 1
                );
                checked += 1;
            }
        }
        assert!(checked > 0);
    }

    #[test]
    fn latch_transition_counters_equal_the_recorded_accepted_time_transitions() {
        let (_, res, diag) = run();
        let (sets, clears) = recorded_latch_transitions(&res);
        assert_eq!(diag.tt_wf.latch_set_count as usize, sets);
        assert_eq!(diag.tt_wf.latch_clear_count as usize, clears);
        assert_eq!(sets, N); // each conductor rewets exactly once
        assert_eq!(clears, 0);
    }
}

/* ======= C.4 — hysteresis at network scale (warm / cold / warm) ======= */

mod warm_cold_warm_hysteresis_cycle {
    use super::*;

    fn run() -> (
        TransientResult,
        openflume_core::diagnostics::SolverDiagnostics,
    ) {
        run_to(30.0)
    }

    fn run_to(
        end_time: f64,
    ) -> (
        TransientResult,
        openflume_core::diagnostics::SolverDiagnostics,
    ) {
        reset_solver_diagnostics();
        // 300 K vapor → 23.5 K liquid (8–9 s, 1 s ramp) → 300 K vapor (20–21 s).
        // The reheat crosses T_wet + ΔT_h with χ_l = 0 (pure vapor) so the latch
        // must clear — exactly once.
        let (c, _) = build_line(Line {
            n_seg: 1,
            end_time,
            dt: Some(0.25),
            inlet_schedule: Some(vec![
                [0.0, 300.0],
                [8.0, 300.0],
                [9.0, 23.5],
                [20.0, 23.5],
                [21.0, 300.0],
                [30.0, 300.0],
            ]),
            ..Default::default()
        });
        let res = transient(&c);
        (res, get_solver_diagnostics())
    }

    #[test]
    fn exactly_one_latch_set_and_one_latch_clear_counters_equal_history() {
        let (res, diag) = run();
        // One step does not converge: t = 0.5 s, where the fluid balance and
        // the wall do not settle together (#89).  Its attempts end with the
        // inner residual stalled (scaled 2.5e-3) or with 0.092 W of ~25 W of
        // tie heat (0.37 %) and 3.6 W of 19 W (19 %) outside the fluid
        // balance, against tol·1e3 = 0.1 % of the tie heat; the watt bar
        // (tol·1e7 W = 10 W) alone would pass them.  The 0.37 % is the same
        // at relaxation 0.3 to 0.9, the tie heat is far above the 1 W guard,
        // and at tolerance 1e-8 the step still misses (0.18 %), so the step
        // has no fixed point within its tolerance; 0.5.2 certified it with
        // the miss unchecked (up to 86 W on this run).  Measured with every
        // step's convergence flag, it is the only such step; the result
        // carries the run's flag alone, so the twin runs place it: the run
        // to 0.25 s converges and the run to 0.5 s does not.
        assert!(!res.converged);
        assert!(run_to(0.25).0.converged);
        assert!(!run_to(0.5).0.converged);
        let h = &res.tt_wf.as_ref().unwrap()["conv1"];
        assert_eq!(count_transitions(&h.rewet_latched, true), 1);
        assert_eq!(count_transitions(&h.rewet_latched, false), 1);
        // Counter/history equality: no per-iteration chatter.
        assert_eq!(diag.tt_wf.latch_set_count, 1);
        assert_eq!(diag.tt_wf.latch_clear_count, 1);
        assert_eq!(diag.tt_wf.invalid_input_count, 0);
        assert_eq!(diag.state_ph_fallback_count.last_resort, 0);
    }

    #[test]
    fn f_wet_monotone_while_latched_fully_wets_dries_to_0_on_clear() {
        let (res, _) = run();
        let h = &res.tt_wf.as_ref().unwrap()["conv1"];
        let k_set = h.rewet_latched.iter().position(|v| *v).unwrap();
        let k_clear = h
            .rewet_latched
            .iter()
            .enumerate()
            .position(|(k, v)| k > k_set && !v)
            .unwrap();
        assert!(k_set > 0 && k_clear > k_set);
        // Front fully traversed during the wet phase.
        assert!(h.f_wet.iter().copied().fold(f64::NEG_INFINITY, f64::max) >= 0.99);
        // Monotone non-decreasing between set and clear (no dewet inside ΔT_h).
        for k in k_set..k_clear {
            assert!(h.f_wet[k] >= *h.f_wet.get(k - 1).unwrap_or(&0.0), "k={k}");
        }
        // Held dry after the clear.
        for k in k_clear..h.f_wet.len() {
            assert_eq!(h.f_wet[k], 0.0, "k={k}");
        }
        // Regime morphology: dry (FB/SP) → wet (NB/DB) → dry again.  The label
        // just BEFORE the clear is legitimately 'FB' (wall hotter than T_wet).
        let dry = |r: &TtWfRegime| matches!(r, TtWfRegime::Fb | TtWfRegime::Sp);
        assert!(dry(&h.regime[0]));
        assert!(
            h.regime[k_set..k_clear]
                .iter()
                .any(|r| matches!(r, TtWfRegime::Nb | TtWfRegime::Db))
        );
        assert!(dry(h.regime.last().unwrap()));
    }
}

/* ======= C.5 — backward compatibility surface ======= */

#[test]
fn a_non_tt_wf_network_carries_no_transient_result_tt_wf_field() {
    let (c, _) = build_line(Line {
        n_seg: 1,
        model: Some("miropolskii"),
        end_time: 1.0,
        dt: Some(0.25),
        ..Default::default()
    });
    let r = transient(&c);
    assert!(r.converged);
    assert!(r.tt_wf.is_none());
}

#[test]
fn a_tt_wf_wall_already_cold_at_t_0_initializes_wetted_memoryless_init() {
    // 25 K wall ≤ T_wet ≈ 32.5 K: init ⇒ { fWet: 1, latched: true }.
    let (c, _) = build_line(Line {
        n_seg: 1,
        end_time: 0.5,
        dt: Some(0.25),
        wall_t0: Some(25.0),
        ..Default::default()
    });
    let r = transient(&c);
    assert!(r.converged);
    let h = &r.tt_wf.as_ref().unwrap()["conv1"];
    assert_eq!(h.f_wet[0], 1.0);
    assert!(h.rewet_latched[0]);
}
