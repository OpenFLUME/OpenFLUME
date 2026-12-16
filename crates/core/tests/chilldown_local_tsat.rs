//! Port of `src/core/__tests__/chilldownLocalTsat.test.ts` (scientific tier).
//!
//! Two-phase chilldown — wall-vs-LOCAL-Tsat regression guard.
//!
//! An audit flagged final wall temperatures `[93.57, 91.66, 88.21, 88.21]` K in
//! the N=4 two-phase LN₂ chilldown as "colder than the saturated inlet fluid"
//! (Tsat at the 0.5169 MPa driving pressure is 94.42 K) and therefore
//! thermodynamically impossible.  That comparison basis is wrong: pressure
//! falls along the line, so the local saturation temperature falls too
//! (77.36 K at the 101325 Pa outlet).  Each wall convects to its ADJACENT fluid
//! node, whose temperature — in two-phase flow — equals Tsat(P_local).
//!
//! Verdict (recorded 2026-08, chilldown baseline audit): FALSE ALARM.  Every
//! wall stays at or above its local Tsat at every time step (minimum margin
//! +0.08 K at s3, t=300 s).  The correct physical asymptote for a wall node is
//! its local fluid temperature; for two-phase flow that is Tsat(P_local),
//! approached from above.
//!
//! All three cases share one N=4 audit chilldown solve
//! (`support::audit::audit_chilldown_config`, `solve_transient`, N₂ real
//! fluid).  The correlation layer that feeds this case (Miropolskii `h` against
//! the adjacent node's state) is verified in `correlations` /
//! `correlations_golden`.

mod support;

use openflume_core::fluids::FluidModelExt;
use openflume_core::schema::TransientResult;
use std::sync::OnceLock;
use support::corr::live;

const N: usize = 4;

fn result() -> &'static TransientResult {
    static RES: OnceLock<TransientResult> = OnceLock::new();
    RES.get_or_init(|| support::solve::transient(&support::audit::audit_chilldown_config()))
}

fn tsat(p: f64) -> f64 {
    live("Nitrogen").saturation_temperature(p).unwrap()
}

#[test]
fn converges_and_every_wall_stays_at_or_above_local_tsat_at_all_time_steps() {
    let res = result();
    assert!(res.converged);
    // Tolerance rationale: the measured minimum margin over the run is +0.08 K
    // (s3, t = 300 s, still converging down to local Tsat).  0.25 K absorbs
    // solver noise while failing loudly if a wall ever drops meaningfully
    // below local saturation — the impossible case.
    const TOL: f64 = 0.25;
    for i in 0..=N {
        for k in 0..res.times.len() {
            let t_wall = res.solid_nodes.as_ref().unwrap()[format!("s{i}").as_str()].temperature[k];
            let p_local = res.nodes[format!("f{i}").as_str()].pressure[k];
            let t_sat = tsat(p_local);
            assert!(
                t_wall >= t_sat - TOL,
                "s{i} at t={}s: Twall={t_wall:.3} < Tsat(P_local={p_local:.0})={t_sat:.3}",
                res.times[k]
            );
        }
    }
}

#[test]
fn interior_fluid_nodes_end_two_phase_and_pinned_at_local_tsat() {
    let res = result();
    let last = res.times.len() - 1;
    for i in 1..N {
        let f = &res.nodes[format!("f{i}").as_str()];
        let q = f.quality.as_ref().unwrap()[last];
        let (p_local, t_fluid) = (f.pressure[last], f.temperature[last]);
        assert!(q > 0.0 && q < 1.0, "f{i} quality {q}");
        // HEM two-phase node temperature must equal local saturation temperature.
        assert!(
            (t_fluid - tsat(p_local)).abs() < 0.1,
            "f{i} Tfluid vs Tsat(P_local)"
        );
        assert!(p_local < 0.5169e6);
    }
    // The audit's s3 value: above local Tsat, not below inlet Tsat.
    let t_sat_f3 = tsat(res.nodes["f3"].pressure[last]);
    let t_wall_s3 = res.solid_nodes.as_ref().unwrap()["s3"].temperature[last];
    assert!(t_wall_s3 > t_sat_f3);
    assert!(t_wall_s3 - t_sat_f3 < 1.0); // still converging; was +0.08 K
}

#[test]
fn walls_approach_local_fluid_temperature_from_above() {
    let res = result();
    let last = res.times.len() - 1;
    for i in 1..N {
        let t_wall = res.solid_nodes.as_ref().unwrap()[format!("s{i}").as_str()].temperature[last];
        let t_fluid = res.nodes[format!("f{i}").as_str()].temperature[last];
        assert!(t_wall >= t_fluid - 0.05, "s{i}");
    }
}
