//! Two-phase LN₂ line chilldown validation (GFSSP Fig. 14, AIAA 2015-3850
//! §IV.C) on the real-fluid nitrogen model with HEM mixture properties and the
//! Miropolskii film-boiling correlation, plus the TT-WF / fluid-front builder
//! plumbing and the subcooled-flashing energy-conservation regression.  (The
//! builder-vs-golden tests are `chilldown_two_phase.rs`.)
//!
//! The base solve is N = 4 on the full 60.96 m line (dt 15 s, 300 s).  The two
//! TS `describeSlow` blocks (RUN_SLOW=1) are `#[ignore]`d with the same marker.
//! Tolerances are the TypeScript ones.

use openflume_core::math::DetMath;
use openflume_core::schema::{ConductorId, NodeId};

mod support;

use std::sync::OnceLock;

use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::schema::TransientResult;
use openflume_core::validate::validate_network;
use openflume_validation::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use serde_json::Value;
use support::{solve_transient, to_json};

const N: usize = 4;
const T_INIT: f64 = 300.0;

fn station_solid_ids(n: usize) -> Vec<String> {
    let seg_l = 60.96 / n as f64;
    [6.096, 24.384, 42.98, 60.35]
        .iter()
        .enumerate()
        .map(|(idx, x)| {
            let mut i = (x / seg_l + 0.5).floor() as i64; // Math.round
            if idx == 3 {
                i = i.min(n as i64 - 1);
            }
            format!("s{}", i.max(1).min(n as i64 - 1))
        })
        .collect()
}

fn chilldown_time(temps: &[f64], times: &[f64], threshold: f64) -> Option<f64> {
    temps.iter().position(|&t| t < threshold).map(|i| times[i])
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

fn solid<'a>(r: &'a TransientResult, id: &str) -> &'a [f64] {
    &r.solid_nodes.as_ref().unwrap()[id].temperature
}

fn nitrogen() -> &'static RealFluid {
    static F: OnceLock<RealFluid> = OnceLock::new();
    F.get_or_init(|| RealFluid::new("Nitrogen").unwrap())
}

fn base_res() -> &'static TransientResult {
    static R: OnceLock<TransientResult> = OnceLock::new();
    R.get_or_init(|| {
        let cfg = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(N),
            length: Some(60.96),
            driving_pressure: Some(0.5169e6),
            outlet_pressure: Some(101325.0),
            dt: Some(15.0),
            end_time: Some(300.0),
            time_stepping: Some("fixed"),
            ..Default::default()
        })
        .unwrap();
        solve_transient(&cfg).unwrap()
    })
}

fn t_inlet() -> f64 {
    nitrogen().saturation_temperature(0.5169e6).unwrap()
}

fn node_enthalpy(p: f64, t: f64, q: Option<f64>) -> f64 {
    match q {
        Some(q) if (0.0..=1.0).contains(&q) => nitrogen().enthalpy_pq(p, q).unwrap(),
        _ => nitrogen().enthalpy_pt(p, t).unwrap(),
    }
}

/// TS `quality` is `undefined` outside the dome; the Rust series carry NaN.
fn q_at(r: &TransientResult, id: &str, k: usize) -> Option<f64> {
    r.nodes[id]
        .quality
        .as_ref()
        .and_then(|q| q.get(k))
        .copied()
        .filter(|q| !q.is_nan())
}

mod two_phase_chilldown_validation_gfssp_fig_14 {
    use super::*;

    #[test]
    fn chilldown_1_fig_15_structure_plateau_downstream_steepening_gaps_asymptote() {
        let res = base_res();
        let stations = station_solid_ids(N);
        assert!(res.converged);
        assert_no_nan(res);
        let total_drop = T_INIT - t_inlet();

        // (a) Plateau fraction (25 %-drop vs 75 %-drop time ratio)
        let ratios: Vec<f64> = stations
            .iter()
            .map(|s| {
                let temps = solid(res, s);
                let at = |f: f64| {
                    res.times[temps
                        .iter()
                        .position(|&t| t < T_INIT - f * total_drop)
                        .unwrap()]
                };
                at(0.25) / at(0.75)
            })
            .collect();
        println!("Plateau ratios (25% vs 75% drop): {ratios:?}");
        assert!(ratios[2] >= 0.65, "{}", ratios[2]);
        for r in &ratios[1..] {
            assert!(*r >= 0.45, "{r}");
        }

        // (b) Downstream steepening — max |dT/dt| increases along the line.
        let slopes: Vec<f64> = stations
            .iter()
            .map(|s| {
                let temps = solid(res, s);
                (1..temps.len())
                    .map(|i| ((temps[i] - temps[i - 1]) / (res.times[i] - res.times[i - 1])).abs())
                    .fold(0.0, f64::max)
            })
            .collect();
        println!("Max |dT/dt| ordering: {slopes:?}");
        assert!(slopes.last().unwrap() > &slopes[0]);

        // (c) Contracting completion gaps (sequential + non-increasing gaps)
        let t_comp: Vec<f64> = stations
            .iter()
            .map(|s| {
                chilldown_time(solid(res, s), &res.times, T_INIT - 0.9 * total_drop)
                    .expect("completes")
            })
            .collect();
        println!("Station completion times (90% drop): {t_comp:?}");
        for i in 0..t_comp.len() - 1 {
            // Coarse N may map two paper stations to the same node (equal time).
            assert!(t_comp[i] <= t_comp[i + 1]);
        }
        let gaps: Vec<f64> = (1..t_comp.len())
            .map(|i| t_comp[i] - t_comp[i - 1])
            .collect();
        println!("Gaps: {gaps:?}");
        for i in 0..gaps.len() - 1 {
            assert!(gaps[i] >= gaps[i + 1]);
        }

        // (d) Common asymptote — final wall temperatures approach Tsat
        // (coarse dt = 15: the slow tail is not fully resolved, wide band).
        let finals: Vec<f64> = stations
            .iter()
            .map(|s| *solid(res, s).last().unwrap())
            .collect();
        println!("Final wall temperatures: {finals:?}");
        for f in &finals {
            assert!((f - t_inlet()).abs() < 10.0, "{f}");
        }
        let spread = finals.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
            - finals.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(spread < 8.0, "{spread}");
    }

    // TS `describeSlow` (RUN_SLOW=1): "2. Table 6 comparison + pressure trend (N=3 sweep, 3 solves)".
    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1), N=3 three-pressure sweep"]
    fn chilldown_2_runs_the_3_pressure_sweep_with_monotone_chilldown_times_and_mdots() {
        let mut results = vec![];
        for p_in in [0.4257e6, 0.5169e6, 0.598e6] {
            let cfg = build_chilldown_two_phase(&ChilldownOptions {
                segments: Some(3),
                length: Some(60.96),
                driving_pressure: Some(p_in),
                outlet_pressure: Some(101325.0),
                dt: Some(10.0),
                end_time: Some(300.0),
                time_stepping: Some("fixed"),
                ..Default::default()
            })
            .unwrap();
            let res = solve_transient(&cfg).unwrap();
            assert!(res.converged);
            assert_no_nan(&res);
            // Station analog: s2 (x ≈ 40.6 m), same definition at every pressure.
            let t100 = chilldown_time(solid(&res, "s2"), &res.times, 100.0);
            let m = &res.branches["pipe0"].mdot;
            results.push((t100, m.iter().sum::<f64>() / m.len() as f64));
        }
        println!("Pressure trend: {results:?}");
        // The paper reports 150–160 s at 0.5169 MPa; the s2 analog gives ~110 s;
        // [75, 320] s brackets both and the discretisation error.
        let mid = results[1].0.expect("0.5169 MPa crossing");
        assert!((75.0..=320.0).contains(&mid), "{mid}");
        for i in 0..results.len() - 1 {
            assert!(results[i + 1].0.unwrap() < results[i].0.unwrap());
            assert!(results[i + 1].1 > results[i].1);
        }
    }

    #[test]
    fn chilldown_3_energy_accounting_within_10_percent() {
        let res = base_res();
        let (d, od) = (0.015875f64, 0.01905f64);
        let a_metal = std::f64::consts::PI / 4.0 * (od * od - d * d);
        let mass_solid = 8960.0 * a_metal * (60.96 / 4.0);
        // Wall energy change (all solid nodes, including boundaries)
        let d_e_wall: f64 = res
            .solid_nodes
            .as_ref()
            .unwrap()
            .values()
            .map(|s| mass_solid * 385.0 * (s.temperature.last().unwrap() - s.temperature[0]))
            .sum();

        // Net enthalpy flux integral — two-phase-aware
        let h_in = nitrogen().enthalpy_pq(0.5169e6, 0.0).unwrap();
        let mdot_in = &res.branches["pipe0"].mdot;
        let mdot_out = &res.branches["pipe3"].mdot;
        let (p_out, t_out) = (&res.nodes["f3"].pressure, &res.nodes["f3"].temperature);
        let mut q_flux = 0.0;
        for k in 1..res.times.len() {
            let dt = res.times[k] - res.times[k - 1];
            let h_prev = node_enthalpy(p_out[k - 1], t_out[k - 1], q_at(res, "f3", k - 1));
            let h_curr = node_enthalpy(p_out[k], t_out[k], q_at(res, "f3", k));
            let (in_prev, in_curr) = (mdot_in[k - 1] * h_in, mdot_in[k] * h_in);
            let (out_prev, out_curr) = (mdot_out[k - 1] * h_prev, mdot_out[k] * h_curr);
            q_flux += 0.5 * (in_prev - out_prev + (in_curr - out_curr)) * dt;
        }
        let margin = (d_e_wall - q_flux).abs() / d_e_wall.abs().max(q_flux.abs()).max(1.0);
        println!(
            "Energy balance: dE_wall={:.1} kJ Q_flux={:.1} kJ margin={:.2}%",
            d_e_wall / 1e3,
            q_flux / 1e3,
            margin * 100.0
        );
        assert!(margin < 0.1, "{margin}");
    }

    #[test]
    fn chilldown_4_physics_sanity_boiling_front_h_variation_no_nan() {
        let res = base_res();
        assert!(res.converged);
        assert_no_nan(res);
        // Mid-chilldown: at least one internal node is two-phase
        let mid = res.times.len() / 2;
        let two_phase = (1..N)
            .filter(|i| q_at(res, &format!("f{i}"), mid).is_some_and(|q| q > 0.0 && q < 1.0))
            .count();
        println!("Two-phase nodes at mid-chilldown: {two_phase}");
        assert!(two_phase >= 1);

        // Effective h varies along the line and over time
        let h_all: Vec<f64> = res
            .conductors
            .iter()
            .flat_map(|m| m.values())
            .filter_map(|c| c.heat_transfer_coeff.as_ref())
            .flatten()
            .copied()
            .filter(|h| h.is_finite())
            .collect();
        let h_min = h_all.iter().cloned().fold(f64::INFINITY, f64::min);
        let h_max = h_all.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        println!("h range: {h_min:.1} – {h_max:.1} W/m²K");
        assert!(h_max > h_min + 1.0);
    }
}

// Darr–Hartwig LH2 pressure trend — regression for the 2026-08-07 fix: pre-fix
// the D-H LH2 chilldown times were monotonically INVERTED in pressure.
mod darr_hartwig_lh2_pressure_trend_regression_n_3_2_solves {
    use super::*;

    // TS `describeSlow` (RUN_SLOW=1).
    #[test]
    #[ignore = "slow: TS describeSlow (RUN_SLOW=1), two N=3 LH2 solves"]
    fn t_chill_111_72_psia_below_t_chill_74_97_psia_both_crossings_finite() {
        let mut times = vec![];
        for psia in [74.97, 111.72] {
            let cfg = build_chilldown_two_phase(&ChilldownOptions {
                segments: Some(3),
                length: Some(60.96),
                driving_pressure: Some(psia * 6894.757293168),
                outlet_pressure: Some(101325.0),
                outlet_temperature: Some(300.0),
                initial_temperature: Some(300.0),
                fluid_name: Some("ParaHydrogen".into()),
                outlet_wall_coupling: Some("upwind"),
                correlation_model: Some("darrHartwig"),
                dt: Some(5.0),
                end_time: Some(150.0),
                time_stepping: Some("fixed"),
                ..Default::default()
            })
            .unwrap();
            let res = solve_transient(&cfg).unwrap();
            assert!(res.converged);
            assert_no_nan(&res);
            // station analog s2 (x = 40.64 m), fixed 100 K threshold at every pressure
            times.push(chilldown_time(solid(&res, "s2"), &res.times, 100.0).expect("crossing"));
        }
        println!(
            "D-H LH2 trend: 74.97 psia -> {:.1} s | 111.72 psia -> {:.1} s",
            times[0], times[1]
        );
        // THE regression: pre-fix code gives times[1] ≫ times[0] (or no crossing)
        assert!(times[1] < times[0]);
    }
}

mod build_chilldown_two_phase_correlation_model_tt_wf_plumbing {
    use super::*;

    fn conv_list(c: &Value) -> Vec<&Value> {
        c["conductors"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["type"]["kind"] == "convection")
            .collect()
    }

    #[test]
    fn sets_model_axial_position_segment_length_on_every_convection_conductor_params_unset() {
        let (n, l) = (3usize, 60.96);
        let cfg = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(n),
            length: Some(l),
            correlation_model: Some("ttWf"),
            outlet_wall_coupling: Some("upwind"),
            ..Default::default()
        })
        .unwrap();
        let v = to_json(&cfg);
        let seg_l = l / n as f64;
        let convs = conv_list(&v);
        assert_eq!(convs.len(), n + 1);
        for (i, c) in convs.iter().enumerate() {
            let corr = &c["type"]["correlation"];
            assert_eq!(corr["model"], "ttWf");
            // Same axialPosition convention as darrHartwig: the WALL node's x.
            assert!((corr["axialPosition"].as_f64().unwrap() - i as f64 * seg_l).abs() < 5e-13);
            assert!((corr["segmentLength"].as_f64().unwrap() - seg_l).abs() < 5e-13);
            // The two physical parameters are NEVER set by the builder.
            assert!(corr.get("frontEnergyFactor").is_none());
            assert!(corr.get("rewetHysteresisOffsetK").is_none());
        }
        assert_eq!(validate_network(&cfg), Vec::<String>::new());
    }

    #[test]
    fn default_preserving_omitting_correlation_model_keeps_the_legacy_miropolskii_config() {
        let cfg = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(2),
            length: Some(6.0),
            ..Default::default()
        })
        .unwrap();
        let v = to_json(&cfg);
        for c in conv_list(&v) {
            let corr = &c["type"]["correlation"];
            assert_eq!(corr["model"], "miropolskii");
            assert!(corr.get("segmentLength").is_none());
            assert!(corr.get("axialPosition").is_none());
        }
    }

    fn short_options(front: bool) -> ChilldownOptions {
        ChilldownOptions {
            segments: Some(2),
            length: Some(6.0),
            driving_pressure: Some(0.5169e6),
            outlet_pressure: Some(101325.0),
            outlet_temperature: Some(300.0),
            initial_temperature: Some(300.0),
            fluid_name: Some("Nitrogen".into()),
            outlet_wall_coupling: Some("upwind"),
            correlation_model: Some("ttWf"),
            fluid_front: if front { Some(true) } else { None },
            dt: Some(2.5),
            end_time: Some(5.0),
            time_stepping: Some("fixed"),
            ..Default::default()
        }
    }

    #[test]
    fn a_short_tt_wf_solve_converges_and_records_accepted_step_aligned_histories() {
        let res =
            solve_transient(&build_chilldown_two_phase(&short_options(false)).unwrap()).unwrap();
        assert!(res.converged);
        assert_no_nan(&res);
        let tt = res.tt_wf.as_ref().expect("ttWf histories");
        let mut ids: Vec<&ConductorId> = tt.keys().collect();
        ids.sort();
        assert_eq!(ids, ["conv0", "conv1", "conv2"]);
        for h in tt.values() {
            assert_eq!(h.f_wet.len(), res.times.len());
            assert_eq!(h.rewet_latched.len(), res.times.len());
            assert_eq!(h.regime.len(), res.times.len());
            // Warm 300 K walls (≫ T_wet) initialise UNWETTED (memoryless init).
            assert!(!h.rewet_latched[0]);
            assert_eq!(h.f_wet[0], 0.0);
            assert!(h.f_wet.iter().all(|f| (0.0..=1.0).contains(f)));
        }
    }

    // fluidFront: true plumbing
    #[test]
    fn flags_every_tt_wf_conductor_and_marks_the_inlet_boundary_leaves_outlet_unmarked() {
        let n = 3;
        let cfg = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(n),
            length: Some(60.96),
            correlation_model: Some("ttWf"),
            outlet_wall_coupling: Some("upwind"),
            fluid_front: Some(true),
            ..Default::default()
        })
        .unwrap();
        let v = to_json(&cfg);
        let convs = conv_list(&v);
        assert_eq!(convs.len(), n + 1);
        for c in convs {
            let corr = &c["type"]["correlation"];
            assert_eq!(corr["model"], "ttWf");
            assert_eq!(corr["fluidFront"], true);
            assert!(corr.get("frontEnergyFactor").is_none());
            assert!(corr.get("rewetHysteresisOffsetK").is_none());
        }
        for nd in v["nodes"].as_array().unwrap() {
            if nd["id"] == "f0" {
                assert_eq!(nd["type"], "boundary");
                assert_eq!(nd["fluidFrontInlet"], 1.0);
            } else {
                assert!(nd.get("fluidFrontInlet").is_none(), "{}", nd["id"]);
            }
        }
        assert_eq!(validate_network(&cfg), Vec::<String>::new());
    }

    #[test]
    fn tt_wf_only_guard_fluid_front_on_a_non_tt_wf_model_errors_at_build_time() {
        let e = build_chilldown_two_phase(&ChilldownOptions {
            fluid_front: Some(true),
            ..Default::default()
        })
        .unwrap_err();
        assert!(
            e.to_string().contains("requires correlationModel 'ttWf'"),
            "{e}"
        );
        let e = build_chilldown_two_phase(&ChilldownOptions {
            correlation_model: Some("darrHartwig"),
            fluid_front: Some(true),
            ..Default::default()
        })
        .unwrap_err();
        assert!(
            e.to_string().contains("requires correlationModel 'ttWf'"),
            "{e}"
        );
    }

    #[test]
    fn default_preserving_omitting_fluid_front_sets_no_flag_and_no_inlet_marker() {
        let cfg = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(2),
            length: Some(6.0),
            correlation_model: Some("ttWf"),
            ..Default::default()
        })
        .unwrap();
        let v = to_json(&cfg);
        for c in conv_list(&v) {
            assert!(c["type"]["correlation"].get("fluidFront").is_none());
        }
        for nd in v["nodes"].as_array().unwrap() {
            assert!(nd.get("fluidFrontInlet").is_none());
        }
    }

    #[test]
    fn a_short_gated_solve_converges_and_records_1_1_aligned_front_histories_for_the_internal_nodes()
     {
        let res =
            solve_transient(&build_chilldown_two_phase(&short_options(true)).unwrap()).unwrap();
        assert!(res.converged);
        assert_no_nan(&res);
        // Front histories exist for the INTERNAL fluid nodes only (f1 of N = 2).
        let ff = res.fluid_front.as_ref().expect("fluidFront");
        let mut ids: Vec<&NodeId> = ff.keys().collect();
        ids.sort();
        assert_eq!(ids, ["f1"]);
        let h = &ff["f1"];
        assert_eq!(h.fraction.len(), res.times.len());
        assert_eq!(h.fraction[0], 0.0); // warm-filled line at t = 0
        assert!(h.fraction.iter().all(|a| (0.0..=1.0).contains(a)));
        // TT-WF histories still record alongside.
        let mut tt: Vec<&ConductorId> = res.tt_wf.as_ref().unwrap().keys().collect();
        tt.sort();
        assert_eq!(tt, ["conv0", "conv1", "conv2"]);
    }
}

// Regression: subcooled flashing must conserve energy (the parked-state bug).
// Pre-fix, the trust-region-stalled Newton was falsely certified converged and
// the trajectory froze at t ≈ 120 s with a ≈ 46 kW enthalpy-flux imbalance
// (215 % global non-closure).  Two invariants: (a) every step's scaled residual
// is below the tol·1e3 bar; (b) the global enthalpy balance closes within 12 %
// of the inlet flux over each of the last 10 steps (measured post-fix: worst
// 9.66 % at the front-passage step — a certification-lag artifact, see the TS
// header; the bar is ~18× below the regression it guards, do NOT tighten it).
mod subcooled_flashing_chilldown_energy_conservation_invariant {
    use super::*;

    /// The t = 40→50 and 90→100 s steps have no fixed point the outer
    /// iteration reaches: the second is an exact limit cycle of the outer
    /// iteration (period 5–10 in both the 0.5.2 and this solver), the first
    /// stops when its inner Newton loses convergence, and neither closes the
    /// wall-tie energy balance at any tolerance from 1e-5 to 1e-12
    /// (docs/dev/verification-record.md).  Both report non-converged; every
    /// step of the last ten closes its global enthalpy balance within 12 %.
    #[test]
    fn the_limit_cycle_steps_report_non_converged_and_the_last_ten_steps_close_within_12_percent() {
        let n_sub = 3usize;
        let cfg = build_chilldown_two_phase(&ChilldownOptions {
            segments: Some(n_sub),
            length: Some(60.96),
            driving_pressure: Some(86.73 * 6894.757),
            outlet_pressure: Some(101325.0),
            outlet_temperature: Some(300.0),
            initial_temperature: Some(300.0),
            inlet_temperature: Some(76.0), // subcooled LN2 inlet (Table-6 −322.87 °F)
            outlet_wall_coupling: Some("upwind"),
            dt: Some(10.0),
            end_time: Some(200.0),
            time_stepping: Some("fixed"),
            ..Default::default()
        })
        .unwrap();
        let res = solve_transient(&cfg).unwrap();
        assert!(!res.aborted.unwrap_or(false));
        assert!(!res.converged);
        assert_no_nan(&res);

        // (a) per-step residual certification (pre-fix parked steps: scaled ~1.3)
        let tol = cfg.settings.tolerance;
        let worst_scaled = res
            .step_residuals_scaled
            .as_ref()
            .unwrap()
            .iter()
            .cloned()
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(worst_scaled < tol * 1e3, "{worst_scaled}");

        // (b) global energy balance over the last 10 steps with the solver's own
        // per-node enthalpy traces, upwind convention for both boundary fluxes.
        let steps = res.times.len();
        let seg_l = 60.96 / n_sub as f64;
        let vol = std::f64::consts::PI / 4.0 * 0.015875f64.dpowi(2) * seg_l;
        let dt = 10.0;
        let v = to_json(&cfg);
        let internal: Vec<String> = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["type"] == "internal")
            .map(|x| x["id"].as_str().unwrap().to_string())
            .collect();
        // Wall heat enters the fluid CV only through conductors attached to an
        // INTERNAL fluid node (conv0 heats the fixed-state inlet boundary).
        let cv_conds: Vec<String> = v["conductors"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| {
                c["id"].as_str().unwrap().starts_with("conv")
                    && (internal.contains(&c["from"].as_str().unwrap().to_string())
                        || internal.contains(&c["to"].as_str().unwrap().to_string()))
            })
            .map(|c| c["id"].as_str().unwrap().to_string())
            .collect();
        let h = |id: &str, k: usize| res.nodes[id].properties.enthalpy.as_ref().unwrap()[k];
        let u =
            |id: &str, k: usize| h(id, k) - res.nodes[id].pressure[k] / res.nodes[id].density[k];

        let (mut worst_rel, mut worst_k, mut imb, mut thru) = (0.0f64, 0usize, 0.0f64, 0.0f64);
        for k in steps - 10..steps {
            let m_in = res.branches["pipe0"].mdot[k];
            let m_out = res.branches[format!("pipe{}", n_sub - 1).as_str()].mdot[k];
            let in_flux = if m_in >= 0.0 {
                m_in * h("f0", k)
            } else {
                m_in * h("f1", k)
            };
            let out_flux = if m_out >= 0.0 {
                m_out * h(&format!("f{}", n_sub - 1), k)
            } else {
                m_out * h(&format!("f{n_sub}"), k)
            };
            let wall_heat: f64 = cv_conds
                .iter()
                .map(|c| res.conductors.as_ref().unwrap()[c.as_str()].heat_rate[k])
                .sum();
            let storage: f64 = internal
                .iter()
                .map(|id| {
                    (res.nodes[id.as_str()].density[k] * vol * u(id, k)
                        - res.nodes[id.as_str()].density[k - 1] * vol * u(id, k - 1))
                        / dt
                })
                .sum();
            // heatRate = G·(T_fluid − T_solid) ⇒ heat INTO the fluid CV is −wallHeat.
            let resid = in_flux - out_flux - wall_heat - storage;
            let rel = resid.abs() / in_flux.abs().max(1.0);
            if rel > worst_rel {
                worst_rel = rel;
                worst_k = k;
            }
            imb += resid * dt;
            thru += in_flux.abs() * dt;
        }
        println!(
            "subcooled energy closure: worst per-step non-closure = {:.2}% of inlet flux (t={}s); energy-integrated = {:.2}%",
            worst_rel * 100.0,
            res.times[worst_k],
            imb.abs() / thru.max(1.0) * 100.0
        );
        assert!(worst_rel < 0.12, "{worst_rel}");

        // The parked state also never crossed the chilldown threshold: the
        // downstream wall must actually chill (physics, not bookkeeping).
        let fin = steps - 1;
        let t_sat_local = nitrogen()
            .saturation_temperature(res.nodes[format!("f{}", n_sub - 1).as_str()].pressure[fin])
            .unwrap();
        assert!(solid(&res, &format!("s{n_sub}"))[fin] < t_sat_local + 15.0);
    }
}
