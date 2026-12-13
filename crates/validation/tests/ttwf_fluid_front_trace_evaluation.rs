//! Tests for the TT-WF + fluid-front trace-evaluation plumbing (port of
//! `ttwfFluidFrontTraceEvaluation.test.ts`) — the artifact/summary layer of the
//! Phase-3B fixed-parameter falsification campaign.
//!
//! SCOPE DISCIPLINE (same as `ttwf_trace_evaluation.rs`): these tests pin the
//! PLUMBING — pre-registered configuration echo, accepted-step front-fraction
//! history summarization with hand-computed expectations, per-station
//! front-arrival interpolation (incl. the boundary anchors), and the
//! recorded-series tracer-conservation audit arithmetic.  They deliberately do
//! NOT pin any numerical model-error value from a real solve.

use indexmap::IndexMap;
use openflume_core::tt_wf::TTWF_DEFAULT_PARAMS;
use openflume_validation::nbs_chilldown::{Station, station_x_m};
use openflume_validation::ttwf_fluid_front_trace_evaluation::*;
use openflume_validation::ttwf_trace_evaluation::TTWF_PREREGISTERED_PARAMS;

fn close(a: f64, b: f64, digits: i32) {
    assert!((a - b).abs() < 10f64.powi(-digits) / 2.0, "{a} vs {b} (digits {digits})");
}

#[test]
fn echoes_the_fixed_front_configuration_and_matches_the_tt_wf_preregistered_vector() {
    assert!(TTWF_FLUID_FRONT_PREREGISTERED.fluid_front);
    assert_eq!(TTWF_FLUID_FRONT_PREREGISTERED.fluid_front_inlet, 1.0);
    // The TT-WF parameter vector under test is the SAME pre-registered
    // vector as the ungated campaign — no second tuning surface.
    assert_eq!(TTWF_FLUID_FRONT_PREREGISTERED.front_energy_factor, TTWF_PREREGISTERED_PARAMS.front_energy_factor);
    assert_eq!(
        TTWF_FLUID_FRONT_PREREGISTERED.rewet_hysteresis_offset_k,
        TTWF_PREREGISTERED_PARAMS.rewet_hysteresis_offset_k
    );
    // … and both equal the core defaults (the driver self-checks this too).
    assert_eq!(TTWF_DEFAULT_PARAMS.front_energy_factor, TTWF_PREREGISTERED_PARAMS.front_energy_factor);
    assert_eq!(TTWF_DEFAULT_PARAMS.rewet_hysteresis_offset_k, TTWF_PREREGISTERED_PARAMS.rewet_hysteresis_offset_k);
}

const TIMES: [f64; 5] = [0.0, 1.0, 2.0, 3.0, 4.0];

#[test]
fn extracts_smooth_a_crossings_and_bounds_with_hand_computed_values() {
    // a: 0 → 0.2 → 0.6 → 1 → 1: 0.5 crossing between k=1 and k=2 at
    // 1 + 0.3/0.4 = 1.75; 0.99 crossing between k=2 and k=3 at
    // 2 + 0.39/0.4 = 2.975.
    let s = summarize_fluid_front_node_history("f1", 10.16, &TIMES, &[0.0, 0.2, 0.6, 1.0, 1.0]).unwrap();
    assert_eq!(s.node_id, "f1");
    close(s.axial_position_m, 10.16, 12);
    close(s.a50_s.unwrap(), 1.75, 12);
    close(s.a99_s.unwrap(), 2.975, 12);
    assert_eq!(s.final_a, 1.0);
    assert_eq!(s.min_a, 0.0);
    assert_eq!(s.max_a, 1.0);
}

#[test]
fn a_front_that_never_arrives_reports_none_crossings_never_fabricated() {
    let s = summarize_fluid_front_node_history("f3", 30.48, &TIMES, &[0.0, 0.05, 0.1, 0.12, 0.12]).unwrap();
    assert_eq!(s.a50_s, None);
    assert_eq!(s.a99_s, None);
    assert_eq!(s.final_a, 0.12);
    assert_eq!(s.max_a, 0.12);
}

#[test]
fn errors_on_a_history_time_length_mismatch() {
    let e = summarize_fluid_front_node_history("f1", 10.16, &TIMES, &[0.0, 1.0]).unwrap_err().to_string();
    assert!(e.contains("alignment contract"), "{e}");
}

#[test]
fn anchors_the_inlet_boundary_at_a_1_constant_and_interpolates_to_the_exact_station() {
    // One internal node exactly at 2× station 1 (12.192 m): the inlet anchor
    // (x=0, a=1 constant) and the node series [0,0,1,1] give the station-1
    // midpoint field [(1+0)/2, …] = [0.5, 0.5, 1, 1].  'above' 0.5: the
    // first sample STRICTLY above is k=2 (a=1); the smooth crossing is linear
    // between k=1 (0.5) and k=2 (1) at the level 0.5 ⇒ t = 1.  a99: between
    // k=1 and k=2 at 1 + 0.98 = 1.98.
    let times = [0.0, 1.0, 2.0, 3.0];
    let arrivals = fluid_front_station_arrivals(
        &times,
        &[FrontNode { axial_position_m: 2.0 * station_x_m(Station::S1), fraction: vec![0.0, 0.0, 1.0, 1.0] }],
        FrontBoundaryOptions { inlet_x_m: 0.0, inlet_a: 1.0, outlet_x_m: 3.0 * station_x_m(Station::S1) },
        None,
    )
    .unwrap();
    let st1 = arrivals.iter().find(|a| a.station == Station::S1).unwrap();
    close(st1.a50_s.unwrap(), 1.0, 12);
    close(st1.a99_s.unwrap(), 1.98, 12);
}

#[test]
fn the_outlet_anchor_carries_the_upwind_last_internal_node_series() {
    // Two internal nodes at station 2 and halfway to station 4; station 4
    // (60.35 m) sits between the last internal node and the outlet anchor
    // (x = L), which duplicates the upwind series — so the station-4 field
    // equals the last internal node's series exactly.
    let times = [0.0, 1.0, 2.0, 3.0];
    let last = FrontNode { axial_position_m: 50.8, fraction: vec![0.0, 0.0, 0.6, 1.0] };
    let arrivals = fluid_front_station_arrivals(
        &times,
        &[FrontNode { axial_position_m: 10.16, fraction: vec![0.0, 1.0, 1.0, 1.0] }, last],
        FrontBoundaryOptions { inlet_x_m: 0.0, inlet_a: 1.0, outlet_x_m: 60.96 },
        None,
    )
    .unwrap();
    let st4 = arrivals.iter().find(|a| a.station == Station::S4).unwrap();
    // values [0, 0, 0.6, 1]: first k with v > 0.5 is k=2; smooth crossing
    // between k=1 (0) and k=2 (0.6) at level 0.5 ⇒ t = 1 + 0.5/0.6 = 1.8333.
    close(st4.a50_s.unwrap(), 1.0 + 0.5 / 0.6, 9);
}

#[test]
fn a_front_that_never_arrives_yields_none_for_every_station() {
    let times = [0.0, 1.0, 2.0, 3.0];
    let arrivals = fluid_front_station_arrivals(
        &times,
        &[FrontNode { axial_position_m: 10.16, fraction: vec![0.0, 0.1, 0.2, 0.3] }],
        FrontBoundaryOptions { inlet_x_m: 0.0, inlet_a: 0.0, outlet_x_m: 60.96 },
        None,
    )
    .unwrap();
    // With a warm inlet (a_bnd = 0) and a node that never reaches 0.5, no
    // station may report an arrival.
    for a in arrivals {
        assert_eq!(a.a50_s, None);
        assert_eq!(a.a99_s, None);
    }
}

fn node(id: &str, density: [f64; 4]) -> TracerAuditNode {
    TracerAuditNode { id: id.into(), volume_m3: 1.0, density: density.to_vec() }
}

#[test]
fn reproduces_the_be_telescoping_identity_on_a_hand_computed_two_node_example() {
    // Two internal nodes in series, constant masses m1 = m2 = 2 kg,
    // constant inlet mdot = 1 kg/s (a_bnd = 1), outlet mdot = 1 kg/s,
    // dt = 1 s, three steps.  BE commits (upwind):
    //   step 1: a1 = (2·0 + 1·1)/(2/1 + 1) = 1/3;  a2 = (2·0 + 1·a1)/(3) = 1/9
    //   step 2: a1 = (2·(1/3) + 1)/3 = 5/9;        a2 = (2·(1/9) + 5/9)/3 = 7/27
    //   step 3: a1 = (2·(5/9) + 1)/3 = 19/27;      a2 = (2·(7/27) + 19/27)/3 = 33/81
    let a1 = vec![0.0, 1.0 / 3.0, 5.0 / 9.0, 19.0 / 27.0];
    let a2 = vec![0.0, 1.0 / 9.0, 7.0 / 27.0, 33.0 / 81.0];
    let mut fraction = IndexMap::new();
    fraction.insert("f1".to_string(), a1);
    fraction.insert("f2".to_string(), a2);
    let audit = fluid_front_tracer_audit(&FluidFrontTracerAuditInput {
        times_s: vec![0.0, 1.0, 2.0, 3.0],
        nodes: vec![node("f1", [2.0; 4]), node("f2", [2.0; 4])],
        fraction,
        inlet_mdot: vec![1.0; 4],
        outlet_mdot: vec![1.0; 4],
        outlet_upwind_node_id: "f2".into(),
        inlet_boundary_a: 1.0,
    })
    .expect("audit");
    // ΔΣ(m·a) = 2·(19/27 + 33/81) − 0 = 2·(57/81 + 33/81) = 180/81 = 20/9.
    // ∫Φ dt (right rectangle) = Σ_k (1·1 − 1·a2[k+1])·1
    //   = (1 − 1/9) + (1 − 7/27) + (1 − 33/81) = 72/81 + 60/81 + 48/81
    //   = 180/81 = 20/9  — identical (telescoped).
    close(audit.d_stored_tracer_kg, 20.0 / 9.0, 12);
    close(audit.integral_boundary_influx_kg, 20.0 / 9.0, 12);
    close(audit.relative_error.unwrap(), 0.0, 12);
}

#[test]
fn a_mismatch_is_reported_not_hidden_scale_referenced() {
    // Corrupt the f2 series: the audit MUST measure the discrepancy.
    let mut fraction = IndexMap::new();
    fraction.insert("f1".to_string(), vec![0.0, 0.25]); // claims 0.25 kg stored…
    let audit = fluid_front_tracer_audit(&FluidFrontTracerAuditInput {
        times_s: vec![0.0, 1.0],
        nodes: vec![TracerAuditNode { id: "f1".into(), volume_m3: 1.0, density: vec![1.0, 1.0] }],
        fraction,
        inlet_mdot: vec![1.0, 1.0], // …but the boundary supplied 1 kg
        outlet_mdot: vec![0.0, 0.0],
        outlet_upwind_node_id: "f1".into(),
        inlet_boundary_a: 1.0,
    })
    .unwrap();
    close(audit.d_stored_tracer_kg, 0.25, 12);
    close(audit.integral_boundary_influx_kg, 1.0, 12);
    close(audit.relative_error.unwrap(), 0.75, 12);
}

#[test]
fn degenerate_single_sample_results_yield_none_not_a_fabricated_zero() {
    let mut fraction = IndexMap::new();
    fraction.insert("f1".to_string(), vec![0.0]);
    let audit = fluid_front_tracer_audit(&FluidFrontTracerAuditInput {
        times_s: vec![0.0],
        nodes: vec![TracerAuditNode { id: "f1".into(), volume_m3: 1.0, density: vec![1.0] }],
        fraction,
        inlet_mdot: vec![1.0],
        outlet_mdot: vec![0.0],
        outlet_upwind_node_id: "f1".into(),
        inlet_boundary_a: 1.0,
    });
    assert!(audit.is_none());
}
