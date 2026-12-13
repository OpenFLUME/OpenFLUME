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
//! All three cases solve the N=4 audit chilldown (`buildAuditChilldownConfig`,
//! `solve_transient`, N₂ real fluid): pending `transient` + the heos adapter.
//! The correlation layer that feeds this case (Miropolskii `h` against the
//! adjacent node's state) is verified in `correlations` / `correlations_golden`.

macro_rules! pending_transient {
    ($($name:ident: $what:literal,)+) => {$(
        #[test]
        #[ignore = "pending: transient port + heos adapter"]
        fn $name() {
            unimplemented!("{}", concat!("TS: ", $what, " — re-enable when `transient` lands"));
        }
    )+};
}

pending_transient! {
    converges_and_every_wall_stays_at_or_above_local_tsat_at_all_time_steps:
        "solve_transient(buildAuditChilldownConfig()) converges; for every s_i and every recorded time, Twall >= Tsat(P_local(f_i)) − 0.25 K",
    interior_fluid_nodes_end_two_phase_and_pinned_at_local_tsat:
        "final-step f1..f3: 0 < quality < 1, |Tfluid − Tsat(P_local)| < 0.1 K, P_local < 0.5169 MPa; s3 above Tsat(f3) by < 1 K",
    walls_approach_local_fluid_temperature_from_above:
        "final-step Twall(s_i) >= Tfluid(f_i) − 0.05 K for i = 1..3",
}
