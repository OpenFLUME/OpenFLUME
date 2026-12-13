//! Every shipped example and builder option set, solved by the Rust solver and
//! compared field by field with the TypeScript solver's results
//! (`tests/golden/{examples,builders}`, format in `golden/README.md`).
//!
//! Tolerances (relative, per field, against the larger magnitude of the two
//! values; values of a time series are judged against the series' own
//! magnitude so round-off around zero crossings is not amplified):
//!
//! * analytic-fluid cases: `ANALYTIC_TOL` = 1e-9.  The Rust port performs the
//!   same floating-point operations in the same order, so most fields agree to
//!   the last few ulp; libm vs V8 `pow`/`exp`/`log` differences (≤ 1 ulp each)
//!   are amplified by the Newton iterations, never beyond ~1e-12.
//! * real-fluid cases: `REAL_TOL` (see its doc) — `openflume-heos` agrees with
//!   CoolProp 7.2 (coolprop-wasm) to ~1e-12 relative on single-phase flashes
//!   but iterative flashes converge to their own tolerance, and transient
//!   chilldown trajectories amplify that through the dome edge.
//!
//! Solver-noise fields (`residual`, `stepResiduals*`, `ptcDeltaTau`) are
//! reported, not asserted: at convergence they are round-off.
//! Iteration counters must match exactly unless listed in
//! `ITERATION_EXCEPTIONS` (with the reason).

mod support;

use support::golden::{compare, load_case, run_case, truncate_samples};

const ANALYTIC_TOL: f64 = 1e-9;
/// HEOS vs CoolProp: single-phase states agree to ~1e-12, saturation and
/// iterative inversions to ~1e-9 (crates/heos reference tables); a converged
/// network amplifies that by its condition number.
const REAL_TOL: f64 = 1e-6;
/// Long analytic transients whose pipes evaluate Swamee–Jain friction
/// (`log10`, `pow`): libm and V8 may round those 1 ulp apart, and over
/// hundreds of coupled steps the ulp grows to ~3e-9 relative on the decaying
/// tail of the wall heat rates (step 1 is bit-identical; the first ulp
/// appears at step 2).  Measured maximum 3.3e-9 (`chilldown-n15-dt1-end300`).
const ANALYTIC_AMPLIFIED_TOL: f64 = 1e-8;

/// Per-case expectations beyond the default tolerance.
#[derive(Clone, Copy)]
struct Expect {
    tol: f64,
    /// Iteration counters must match (analytic cases).
    counts: bool,
    /// Structural differences accepted, by path substring (with the reason at
    /// the call site).
    allowed_structural: &'static [&'static str],
    /// Compare only the first n samples (a documented bifurcation later).
    prefix: Option<usize>,
}

const ANALYTIC: Expect = Expect {
    tol: ANALYTIC_TOL,
    counts: true,
    allowed_structural: &[],
    prefix: None,
};
const REAL: Expect = Expect {
    tol: REAL_TOL,
    counts: false,
    allowed_structural: &[],
    prefix: None,
};

fn check(kind: &str, id: &str, tol: f64) {
    check_with(kind, id, if tol == ANALYTIC_TOL { ANALYTIC } else { REAL });
}

fn check_with(kind: &str, id: &str, e: Expect) {
    let case = load_case(kind, id);
    let (mut rust, ms) = run_case(&case);
    if let Ok(dir) = std::env::var("GOLDEN_DUMP") {
        std::fs::write(
            format!("{dir}/{id}.json"),
            serde_json::to_string(&rust).unwrap(),
        )
        .unwrap();
    }
    let mut golden_result = case.golden["result"].clone();
    if let Some(n) = e.prefix {
        truncate_samples(&mut golden_result, n);
        truncate_samples(&mut rust, n);
    }
    let rep = compare(&golden_result, &rust);
    let ts_ms = case.golden["wallTimeMs"].as_f64().unwrap_or(f64::NAN);
    println!(
        "GOLDEN {id}: max_rel={:.3e} at {} | residual-noise rel={:.3e} | counts mismatched={} | structural={} | rust {:.1} ms, ts {:.1} ms",
        rep.max_rel,
        rep.max_rel_path,
        rep.max_rel_residual,
        rep.count_mismatches.len(),
        rep.structural.len(),
        ms,
        ts_ms
    );
    for (p, g, r) in rep.count_mismatches.iter().take(10) {
        println!("  count {p}: golden {g} rust {r}");
    }
    for s in rep.structural.iter().take(20) {
        println!("  {s}");
    }
    let unexpected: Vec<_> = rep
        .structural
        .iter()
        .filter(|s| !e.allowed_structural.iter().any(|a| s.contains(a)))
        .collect();
    assert!(
        unexpected.is_empty(),
        "{id}: structural differences {unexpected:?}"
    );
    assert!(
        rep.max_rel <= e.tol,
        "{id}: max rel {} at {} > {}",
        rep.max_rel,
        rep.max_rel_path,
        e.tol
    );
    if e.counts {
        assert!(
            rep.count_mismatches.is_empty(),
            "{id}: iteration counts differ"
        );
    }
}

macro_rules! golden {
    ($name:ident, $kind:literal, $id:literal, analytic) => {
        #[test]
        fn $name() {
            check($kind, $id, ANALYTIC_TOL);
        }
    };
    ($name:ident, $kind:literal, $id:literal, real) => {
        #[test]
        fn $name() {
            check($kind, $id, REAL_TOL);
        }
    };
    ($name:ident, $kind:literal, $id:literal, real, slow) => {
        #[test]
        #[ignore = "slow: long real-fluid transient"]
        fn $name() {
            check($kind, $id, REAL_TOL);
        }
    };
    ($name:ident, $kind:literal, $id:literal, analytic, slow) => {
        #[test]
        #[ignore = "slow: long transient"]
        fn $name() {
            check($kind, $id, ANALYTIC_TOL);
        }
    };
}

// ── examples ────────────────────────────────────────────────────────────
golden!(
    sanity_orifice_hand_calc,
    "examples",
    "sanity-orifice-hand-calc",
    analytic
);
golden!(
    three_pipe_junction,
    "examples",
    "three-pipe-junction",
    analytic
);
golden!(
    water_distribution_network,
    "examples",
    "water-distribution-network",
    analytic
);
golden!(
    heated_pipe_radiating_wall,
    "examples",
    "heated-pipe-with-radiating-wall-conjugate-ht",
    analytic
);
golden!(
    water_water_hx,
    "examples",
    "water-water-counterflow-heat-exchanger",
    analytic
);
golden!(tank_blowdown, "examples", "tank-blowdown", analytic);
golden!(
    capillary_circuit,
    "examples",
    "capillary-circuit-stop-plus-trigger-valve",
    analytic
);
golden!(
    entrapped_air_line,
    "examples",
    "entrapped-air-line",
    analytic
);
golden!(
    lox_rp1_thruster_combustor,
    "examples",
    "lox-rp-1-thruster-combustor",
    analytic
);
/// Tolerance-limited: the step solutions are determined only to the inner
/// Newton's raw bar (tol = 1e-7, i.e. 1e-7 kg/s on the mass rows, relaxation
/// 0.6).  Two Jacobian entries of the very first build differ by 1 ulp (the
/// components' dual pressure drops associate one product differently from
/// the TS dual code — see `components` in PORTING.md); the residual history
/// then differs at 2e-13 and the certified iterates land a few 1e-7 apart,
/// within that bar.  Every iteration count matches.  The largest relative
/// difference is in `seg1.dP` = P_from − P_to, a ~200 Pa difference of MPa
/// pressures (cancellation), hence 1e-3.
#[test]
#[ignore = "slow: 8 s release, minutes in debug"]
fn lox_rp1_thruster_transient() {
    check_with(
        "examples",
        "lox-rp-1-thruster-transient-startup",
        Expect {
            tol: 1e-3,
            ..ANALYTIC
        },
    );
}
golden!(
    spacecraft_radiator,
    "examples",
    "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    real
);
golden!(
    cryogenic_line_cooldown,
    "examples",
    "cryogenic-line-cooldown",
    real,
    slow
);
golden!(
    cryo_tank_vent_control,
    "examples",
    "extension-cryo-tank-vent-control-transient",
    real
);
golden!(
    lh2_tank_no_vent_fill,
    "examples",
    "lh2-tank-no-vent-fill",
    real
);

// ── builders ────────────────────────────────────────────────────────────
golden!(
    lee_martin_default,
    "builders",
    "lee-martin-default",
    analytic
);
golden!(
    lee_martin_dt0_003,
    "builders",
    "lee-martin-dt0.003-end4",
    analytic
);
golden!(
    lee_martin_dt0_01,
    "builders",
    "lee-martin-dt0.01-end4",
    analytic
);
golden!(
    lee_martin_pr3_5,
    "builders",
    "lee-martin-pr3.5-dt0.01-end4",
    analytic
);
golden!(
    lee_martin_alpha0_55,
    "builders",
    "lee-martin-alpha0.55-dt0.01-end4",
    analytic
);
golden!(
    gfr_transient_default,
    "builders",
    "gfr-transient-default",
    analytic
);
golden!(
    gfr_steady_default,
    "builders",
    "gfr-steady-default",
    analytic
);
golden!(
    gfr_steady_p1_05e4_segregated,
    "builders",
    "gfr-steady-p1.05e4-d0.05-segregated",
    analytic
);
golden!(
    gfr_steady_p2_1e4_segregated,
    "builders",
    "gfr-steady-p2.1e4-d0.05-segregated",
    analytic
);
golden!(
    gfr_steady_p1_5e5,
    "builders",
    "gfr-steady-p1.5e5-d0.05",
    analytic
);
golden!(
    gfr_steady_p3e5,
    "builders",
    "gfr-steady-p3e5-d0.05",
    analytic
);
golden!(gfr_steady_helium, "builders", "gfr-steady-helium", analytic);
#[test]
fn chilldown_default() {
    check_with(
        "builders",
        "chilldown-default",
        Expect {
            tol: ANALYTIC_AMPLIFIED_TOL,
            ..ANALYTIC
        },
    );
}
#[test]
fn chilldown_n15_dt1() {
    check_with(
        "builders",
        "chilldown-n15-dt1-end300",
        Expect {
            tol: ANALYTIC_AMPLIFIED_TOL,
            ..ANALYTIC
        },
    );
}
#[test]
fn chilldown_n15_p3e6() {
    check_with(
        "builders",
        "chilldown-n15-p3e6-dt2-end200",
        Expect {
            tol: ANALYTIC_AMPLIFIED_TOL,
            ..ANALYTIC
        },
    );
}
#[test]
fn chilldown_n10_fixed() {
    check_with(
        "builders",
        "chilldown-n10-fixed-dt1-end200",
        Expect {
            tol: ANALYTIC_AMPLIFIED_TOL,
            ..ANALYTIC
        },
    );
}
#[test]
fn chilldown_n10_adaptive() {
    check_with(
        "builders",
        "chilldown-n10-adaptive-end200",
        Expect {
            tol: ANALYTIC_AMPLIFIED_TOL,
            ..ANALYTIC
        },
    );
}
golden!(chilldown2p_default, "builders", "chilldown2p-default", real);
golden!(
    chilldown2p_n4,
    "builders",
    "chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
    real
);
golden!(
    chilldown2p_n3,
    "builders",
    "chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
    real
);
golden!(
    chilldown2p_subcooled,
    "builders",
    "chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
    real
);
/// Finding: the inlet boundary sits at quality 0 exactly.  `enthalpy_pq(P, 0)`
/// lands 1 ulp above the CoolProp value (90821.36816701712 vs …709), and the
/// adapter's reporting bundle then treats the state as single-phase liquid
/// and publishes cp / k / sound speed (and so a Mach number) where
/// TypeScript, 1 ulp inside the dome, omits them.  Every solved value agrees.
#[test]
fn chilldown2p_lh2_dh() {
    check_with(
        "builders",
        "chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150",
        Expect {
            allowed_structural: &[
                "extra in rust: .nodes.f0.specificHeat",
                "extra in rust: .nodes.f0.thermalConductivity",
                "extra in rust: .nodes.f0.speedOfSound",
                "extra in rust: .branches.pipe0.mach",
            ],
            ..REAL
        },
    );
}
golden!(
    chilldown2p_ttwf,
    "builders",
    "chilldown2p-n2-l6-ttwf-dt2.5-end5",
    real
);
golden!(
    chilldown2p_ttwf_front,
    "builders",
    "chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
    real
);
golden!(
    chilldown2p_nbs_sub61,
    "builders",
    "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
    real
);
golden!(
    chilldown2p_nbs_sat86,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
    real
);
golden!(
    chilldown2p_nbs_sat86_noinertia,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
    real
);
/// Finding: a dome-edge bifurcation.  Through t = 75 s (sample 15) the
/// trajectories agree to 7e-8 (after the hard t = 70→75 s step: 448 Newton
/// iterations, 24 outers, matching TypeScript's counts exactly).  At
/// t = 75→80 s node f2 (quality 0.43) quenches to 0.004 in TypeScript but stays
/// at 0.38 in Rust; both runs certify the step (scaled residual 8.5e-10 vs
/// 3.3e-10).  The 7e-8 input difference (HEOS vs CoolProp) selects a
/// different branch of the non-smooth dome-edge fixed point described in
/// docs/solver-convergence.md §2.  Compared up to the bifurcation.
#[test]
fn chilldown2p_nbs_sub74() {
    check_with(
        "builders",
        "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
        Expect {
            prefix: Some(16),
            ..REAL
        },
    );
}
golden!(
    sanity_hydrostatic_column,
    "builders",
    "sanity-hydrostatic-column",
    analytic
);
golden!(sanity_flow_split, "builders", "sanity-flow-split", analytic);
golden!(
    sanity_equal_t_mixing,
    "builders",
    "sanity-equal-t-mixing",
    analytic
);
golden!(
    sanity_tank_equalization,
    "builders",
    "sanity-tank-equalization",
    analytic
);
golden!(
    sanity_conduction_ladder,
    "builders",
    "sanity-conduction-ladder-cooldown",
    analytic
);
golden!(pump_startup, "builders", "pump-startup", analytic);
golden!(
    gfssp_ex13_conduction_rod,
    "builders",
    "gfssp-ex13-conduction-rod",
    analytic
);
golden!(
    gfssp_n2_n2_hx,
    "builders",
    "gfssp-n2-n2-counterflow-hx",
    analytic
);
golden!(
    gfssp_ex5_water_hx,
    "builders",
    "gfssp-ex5-water-water-hx",
    analytic
);
golden!(
    cryogenic_line_chilldown_two_phase,
    "builders",
    "cryogenic-line-chilldown-two-phase",
    real
);
golden!(
    n2o_venturi,
    "builders",
    "nitrous-oxide-cavitating-venturi",
    real
);
golden!(
    n2o_venturi_steady,
    "builders",
    "nitrous-oxide-cavitating-venturi-steady",
    real
);
