//! Every shipped example and builder option set, solved by the Rust solver and
//! compared field by field with the TypeScript solver's results
//! (`tests/golden/{examples,builders}`, format in `golden/README.md`).
//!
//! Tolerances (relative, per field, against the larger magnitude of the two
//! values; values of a time series are judged against the series' own
//! magnitude so round-off around zero crossings is not amplified):
//!
//! * analytic-fluid cases: `ANALYTIC_TOL` = 5e-11.  The Rust port performs the
//!   same floating-point operations in the same order and its elementary
//!   functions are V8's own (`openflume_core::math`), so most cases are bit
//!   identical to TypeScript.  The exception is `pow`, which V8 takes from
//!   the platform (Apple's, for these goldens): its portable stand-in (musl)
//!   rounds ~0.2 % of arguments one ulp apart, amplified by the Newton
//!   iterations to at most 1.75e-11 (`lee-martin-dt0.003-end4`).
//! * real-fluid cases: a per-case tolerance, `real(tol)` at the call site,
//!   about twice the measured maximum rounded up to 1, 2 or 5 × 10ⁿ (kept
//!   at the previous bar where that rule would loosen it), never below
//!   `REAL_TOL_FLOOR`.  `openflume-heos` agrees with CoolProp 7.2
//!   (coolprop-wasm) to ~1e-12 relative on single-phase flashes but iterative
//!   flashes converge to their own tolerance, and transient chilldown
//!   trajectories amplify that through the dome edge.
//!
//! Every measurement is platform-independent: all transcendental functions
//! in the solver and in HEOS are deterministic (`openflume_heos::math`; the
//! std methods are banned by `clippy.toml`), so the values below, measured
//! on macOS arm64, are the values on Linux, Windows and wasm32 as well.
//!
//! # Backend pinning
//!
//! The goldens are TypeScript results on CoolProp HEOS, and this suite is the
//! first link of the verification chain TypeScript → Rust HEOS → tabular.
//! Every real fluid of every case is therefore solved with
//! `params.backend = "heos"`, set explicitly in [`check_with`]
//! (`set_real_fluid_backend`), not with the default backend (tabular since
//! 0.5.0), so the tolerances above keep their meaning (HEOS-vs-CoolProp
//! agreement).  The second link, the tabular backend against HEOS on the
//! same cases, is `tabular_vs_heos.rs`.
//!
//! Solver-noise fields (`residual`, `stepResiduals*`, `ptcDeltaTau`) are
//! reported, not asserted: at convergence they are round-off.
//! Iteration counters must match exactly unless a case lists a `CountAllow`
//! (with the reason).  Non-finite values must match by class (null, NaN, +∞,
//! −∞): the TypeScript dumper spells each one, and the Rust result is encoded
//! the same way (`support::js_value`).

mod support;

use openflume_core::fluid_assignment::set_real_fluid_backend;
use openflume_core::fluids::PropertyBackend;
use openflume_core::schema::{BranchComponent, NetworkConfig, NodeKind, Param};
use serde_json::Value;
use support::golden::{
    GoldenCase, compare, load_case, run_case, take_energy_closure, truncate_samples,
};

const ANALYTIC_TOL: f64 = 5e-11;
/// Lowest per-case real-fluid tolerance.  Below it, the measured values
/// (0 … 8.6e-12) are HEOS-vs-CoolProp ulps.  It was 1e-10 while the
/// platform libm under HEOS added unmeasured ulps of its own on Linux and
/// Windows; with deterministic math the macOS measurement holds everywhere,
/// so the floor is 2× the largest such case (`chilldown2p-n2-l6-ttwf-dt2.5-end5`,
/// 8.6e-12) rounded up.
const REAL_TOL_FLOOR: f64 = 2e-11;
/// Long analytic transients whose pipes evaluate Swamee–Jain friction
/// (`log10`, `pow`): the one-ulp `pow` differences (see the module doc) grow
/// over hundreds of coupled steps on the decaying tail of the wall heat
/// rates.  Measured maximum 2.0e-9 (`chilldown-n15-p3e6-dt2-end200`); three
/// of the five cases are bit identical to TypeScript.
const ANALYTIC_AMPLIFIED_TOL: f64 = 5e-9;

/// Iteration counters allowed to differ: every counter whose path starts
/// with `path`, by at most `max_diff`, in at most `max_entries` places.
#[derive(Clone, Copy)]
struct CountAllow {
    path: &'static str,
    max_diff: f64,
    max_entries: usize,
}

/// Per-case expectations beyond the default tolerance.
#[derive(Clone, Copy)]
struct Expect {
    tol: f64,
    /// Iteration-counter differences accepted (with the reason at the call
    /// site); every other counter must match exactly.
    allowed_counts: &'static [CountAllow],
    /// Structural differences accepted, by path substring (with the reason at
    /// the call site).
    allowed_structural: &'static [&'static str],
    /// Compare only the first n samples (a documented bifurcation later).
    prefix: Option<usize>,
    /// Series judged against a fraction of their own peak (with the reason
    /// at the call site); every other field keeps the plain rule.
    series_floor: Option<SeriesFloor>,
    /// Edit of the shipped example back to the config the golden was
    /// solved on (with the reason at the call site).
    config_patch: Option<fn(&mut NetworkConfig)>,
}

/// Time series compared as |rust − ts| ≤ tol · max(|ts_i|, φ · max_j |ts_j|):
/// a scale floor for quantities that start at or cross zero, where a
/// difference far below the series' peak is not resolvable.
#[derive(Clone, Copy)]
struct SeriesFloor {
    /// JSON pointers of the series (e.g. `/conductors/c1/heatRate`).
    paths: &'static [&'static str],
    phi: f64,
}

/// Takes the series out of both results (so the main comparison skips them)
/// and returns (max relative deviation without the floor, with it).
fn check_series_floor(
    id: &str,
    sf: SeriesFloor,
    golden: &mut Value,
    rust: &mut Value,
) -> (f64, f64) {
    let (mut plain, mut floored) = (0.0_f64, 0.0_f64);
    for path in sf.paths {
        let g = golden.pointer_mut(path).map(Value::take);
        let r = rust.pointer_mut(path).map(Value::take);
        let (Some(Value::Array(g)), Some(Value::Array(r))) = (g, r) else {
            panic!("{id}: series {path} missing or not an array");
        };
        assert_eq!(g.len(), r.len(), "{id}: series {path} length");
        let peak = g
            .iter()
            .filter_map(Value::as_f64)
            .fold(0.0_f64, |a, x| a.max(x.abs()));
        for (i, (gv, rv)) in g.iter().zip(&r).enumerate() {
            let (Some(a), Some(b)) = (gv.as_f64(), rv.as_f64()) else {
                assert_eq!(gv, rv, "{id}: {path}[{i}] non-numeric mismatch");
                continue;
            };
            let d = (a - b).abs();
            if d > 0.0 {
                plain = plain.max(d / a.abs());
                floored = floored.max(d / a.abs().max(sf.phi * peak));
            }
        }
    }
    (plain, floored)
}

const ANALYTIC: Expect = Expect {
    tol: ANALYTIC_TOL,
    allowed_counts: &[],
    allowed_structural: &[],
    prefix: None,
    series_floor: None,
    config_patch: None,
};

/// A real-fluid case asserted at `tol` (see the module doc).
const fn real(tol: f64) -> Expect {
    assert!(tol >= REAL_TOL_FLOOR);
    Expect { tol, ..ANALYTIC }
}

/// Exemption (issue #88): 0.4.1 closed a `valve` or `dynamicCheckValve`
/// without `leakage` to an effective area of max(C_d A·pos, 1e-9 m²), so its
/// goldens include that artificial leak; a closed valve passes no flow.  The
/// case is compared with the leak given back as `leakage` = 1e-9 m² /
/// (C_d A), the same effective area to one ulp, at its plain tolerance.  The
/// move of the shipped model without the leak is stated at each call site
/// and in docs/dev/verification-record.md.  In every one of them the t = 0
/// sample of a valve shut at t = 0, the flow seed and not a solved flow,
/// also moves: from the 0.1 kg/s default guess to 0, the known flow of a
/// shut valve.
fn with_the_0_4_1_closed_valve_leak(config: &mut NetworkConfig) {
    let mut patched = 0;
    for b in &mut config.branches {
        let (BranchComponent::Valve {
            area, cd, leakage, ..
        }
        | BranchComponent::DynamicCheckValve {
            area, cd, leakage, ..
        }) = &mut b.component
        else {
            continue;
        };
        if leakage.is_none() {
            let cd_a = cd.value().unwrap() * area.value().unwrap();
            *leakage = Some(Param::from(1e-9 / cd_a));
            patched += 1;
        }
    }
    assert!(patched > 0, "no valve without leakage");
}

/// [`ANALYTIC`] on the 0.4.1 closed-valve leak.
const ANALYTIC_041_LEAK: Expect = Expect {
    config_patch: Some(with_the_0_4_1_closed_valve_leak),
    ..ANALYTIC
};

/// Compare one case; returns the case and the full (untruncated) Rust result.
fn check_with(kind: &str, id: &str, e: Expect) -> (GoldenCase, Value) {
    let mut case = load_case(kind, id);
    if let Some(patch) = e.config_patch {
        patch(&mut case.config);
    }
    // TypeScript-parity tier: pin HEOS on every real fluid (module doc,
    // "Backend pinning"); analytic cases have none and are unaffected.
    set_real_fluid_backend(&mut case.config, PropertyBackend::Heos);
    let (rust_full, ms) = run_case(&case);
    if let Ok(dir) = std::env::var("GOLDEN_DUMP") {
        std::fs::write(
            format!("{dir}/{id}.json"),
            serde_json::to_string(&rust_full).unwrap(),
        )
        .unwrap();
    }
    let mut rust = rust_full.clone();
    // `energyClosure` is Rust-only: asserted on its own, not compared.
    take_energy_closure(id, &mut rust);
    let mut golden_result = case.golden["result"].clone();
    if let Some(n) = e.prefix {
        truncate_samples(&mut golden_result, n);
        truncate_samples(&mut rust, n);
    }
    let floor_rep = e
        .series_floor
        .map(|sf| check_series_floor(id, sf, &mut golden_result, &mut rust));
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
    if let Some((plain, floored)) = floor_rep {
        println!(
            "  series-floor fields: max_rel={plain:.3e} without the floor, {floored:.3e} with it"
        );
        assert!(
            floored <= e.tol,
            "{id}: series-floor fields max rel {floored} > {}",
            e.tol
        );
    }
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
    let mut used = vec![0usize; e.allowed_counts.len()];
    for (p, g, r) in &rep.count_mismatches {
        let allow = e
            .allowed_counts
            .iter()
            .position(|a| p.starts_with(a.path) && (g - r).abs() <= a.max_diff);
        let Some(k) = allow else {
            panic!("{id}: iteration count {p} differs: golden {g} rust {r}");
        };
        used[k] += 1;
    }
    for (a, n) in e.allowed_counts.iter().zip(&used) {
        assert!(
            *n <= a.max_entries,
            "{id}: {n} counters under {} differ (allowed {})",
            a.path,
            a.max_entries
        );
    }
    (case, rust_full)
}

macro_rules! golden {
    ($name:ident, $kind:literal, $id:literal, analytic_041_leak) => {
        #[test]
        fn $name() {
            check_with($kind, $id, ANALYTIC_041_LEAK);
        }
    };
    ($name:ident, $kind:literal, $id:literal, analytic) => {
        #[test]
        fn $name() {
            check_with($kind, $id, ANALYTIC);
        }
    };
    ($name:ident, $kind:literal, $id:literal, real($tol:expr)) => {
        #[test]
        fn $name() {
            check_with($kind, $id, real($tol));
        }
    };
    ($name:ident, $kind:literal, $id:literal, real($tol:expr), slow) => {
        #[test]
        #[ignore = "slow: long real-fluid transient"]
        fn $name() {
            check_with($kind, $id, real($tol));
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
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed valve passes nothing before it opens at 0.15 s, so
/// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
/// the opening every node pressure stays within 24 Pa and the node 12 peak
/// moves from 1689631.73 to 1689631.57 Pa.  The t = 0 valve ΔP reads the endpoint
/// difference instead of the drop of the 0.1 kg/s guess through the leak
/// (5.0e12 Pa).
golden!(
    entrapped_air_line,
    "examples",
    "entrapped-air-line",
    analytic_041_leak
);
golden!(
    lox_rp1_thruster_combustor,
    "examples",
    "lox-rp-1-thruster-combustor",
    analytic
);
/// Tolerance-limited: the step solutions are determined only to the inner
/// Newton's raw bar (tol = 1e-7, i.e. 1e-7 kg/s on the mass rows, relaxation
/// 0.6), so any ulp difference in a residual or Jacobian entry moves the
/// certified iterates by up to that bar.  It was held to 1e-3 (measured
/// 2.6e-4 in `seg1.dP`, a ~200 Pa difference of MPa pressures) until three
/// such sources were found by comparing every Newton iterate with the
/// TypeScript run: the pipe's dual pressure drop association, the platform
/// `ln` in the CEA table lookup (`js_compat::js_log`), and a u_prev memo that
/// outlived the product-gas swap (`Kernel::invalidate_stag_t_cache`).  All 230
/// Newton iterates of step 1 now reproduce TypeScript bit for bit; measured
/// 8.6e-13 (`seg1.dP[8]`, the same cancellation) at the analytic bar, every
/// iteration count matching.  Scientific tier: ~9 s in the test profile.
#[cfg(feature = "scientific")]
#[test]
fn lox_rp1_thruster_transient() {
    check_with("examples", "lox-rp-1-thruster-transient-startup", ANALYTIC);
}
// Measured 1.1e-9 (.conductors.ax2.heatFlux); 2× would be 5e-9, kept at 2e-9.
golden!(
    spacecraft_radiator,
    "examples",
    "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    real(2e-9)
);
// Measured 1.2e-10 (.conductors.conv16.heatFlux[9]).
golden!(
    cryogenic_line_cooldown,
    "examples",
    "cryogenic-line-cooldown",
    real(5e-10),
    slow
);
/// Measured 4.5e-11 (`.branches.vent.dynamicPressure[75]`).  Six per-step
/// Newton counts differ from TypeScript by one iteration (steps 4, 13, 14,
/// 24, 58, 87: 9↔10, 10↔9, 12↔13) — the vent's relief state sits near its
/// switching point, where the real-fluid ulps decide whether one more
/// iteration is needed; the trajectory itself agrees to 5e-11.  Only that
/// counter, only by ±1, at most six steps.
///
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed vent passes nothing instead of 1.7e-5 to 1.9e-5
/// kg/s, the tank refills faster, three of the six vent openings come one
/// 0.2 s step earlier (8.8, 14.6 and 17.6 s instead of 9, 14.8 and 17.8 s),
/// the peak pressure rises from 322413 to 322737 Pa, and the tank pressure
/// is at most 14.3 kPa apart at a shifted step.
#[test]
fn cryo_tank_vent_control() {
    check_with(
        "examples",
        "extension-cryo-tank-vent-control-transient",
        Expect {
            allowed_counts: &[CountAllow {
                path: ".stepNewtonIterations[",
                max_diff: 1.0,
                max_entries: 6,
            }],
            config_patch: Some(with_the_0_4_1_closed_valve_leak),
            ..real(1e-10)
        },
    );
}
/// Measured 4.9e-8 (`.conductors.ihxAxial3.heatFlux[87]`) on every field
/// except wallCond2's heat rate and flux, which are judged against a floor of
/// φ = 1e-4 of their own peak.  HEOS and CoolProp differ by ~1e-15 relative
/// from t = 0, which leaves the wall temperatures 1–2 ulp (≈ 3.6–7.1e-15 K at
/// 20 K) apart; through the wall conductance (≈ 1 W/K) that is a constant
/// 7.4e-15 W offset, 1.2e-11 of the series' 6.2e-4 W peak, while the heat rate
/// is still ~1e-8 W at sample 8: 7.2e-7 relative to the sample itself (the
/// value Linux CI measured with glibc; with the platform libm on macOS the
/// same offset appeared two samples later, 9.6e-8).  Differences below
/// tol · φ = 2e-11 of the peak are below that resolution; φ = 1e-4 is the
/// smallest decade that covers the 1.2e-11 offset at tol = 2e-7 (φ ≥ 5.9e-5),
/// 1e-6 (the comparator's default floor) does not.  Measured on those two
/// series: 7.2e-7 without the floor, 1.2e-7 with it.  The floor mirrors the
/// heos comparator rule (a scale floor only where a quantity starts at or
/// crosses zero); every other field and every sample above the floor keeps
/// the 2e-7 relative bar.
#[test]
fn lh2_tank_no_vent_fill() {
    check_with(
        "examples",
        "lh2-tank-no-vent-fill",
        Expect {
            series_floor: Some(SeriesFloor {
                paths: &[
                    "/conductors/wallCond2/heatRate",
                    "/conductors/wallCond2/heatFlux",
                ],
                phi: 1e-4,
            }),
            ..real(2e-7)
        },
    );
}

// ── builders ────────────────────────────────────────────────────────────
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed valve passes nothing before it opens at 0.15 s, so
/// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
/// the opening every node pressure stays within 24 Pa and the node 12 peak
/// moves from 1689631.73 to 1689631.57 Pa.  The t = 0 valve ΔP reads the endpoint
/// difference instead of the drop of the 0.1 kg/s guess through the leak
/// (5.0e12 Pa).
golden!(
    lee_martin_default,
    "builders",
    "lee-martin-default",
    analytic_041_leak
);
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed valve passes nothing before it opens at 0.15 s, so
/// the line holds 101350 Pa instead of filling by up to 133 Pa (step 1); after
/// the opening every node pressure stays within 15 Pa and the node 12 peak
/// moves from 1900854.61 to 1900856.19 Pa.  The t = 0 valve ΔP reads the endpoint
/// difference instead of the drop of the 0.1 kg/s guess through the leak
/// (5.0e12 Pa).
golden!(
    lee_martin_dt0_003,
    "builders",
    "lee-martin-dt0.003-end4",
    analytic_041_leak
);
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed valve passes nothing before it opens at 0.15 s, so
/// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
/// the opening every node pressure stays within 24 Pa and the node 12 peak
/// moves from 1689631.73 to 1689631.57 Pa.  The t = 0 valve ΔP reads the endpoint
/// difference instead of the drop of the 0.1 kg/s guess through the leak
/// (5.0e12 Pa).
golden!(
    lee_martin_dt0_01,
    "builders",
    "lee-martin-dt0.01-end4",
    analytic_041_leak
);
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed valve passes nothing before it opens at 0.15 s, so
/// the line holds 101350 Pa instead of filling by up to 26 Pa (step 1); after
/// the opening every node pressure stays within 12 Pa and the node 12 peak
/// moves from 582628.19 to 582628.22 Pa.  The t = 0 valve ΔP reads the endpoint
/// difference instead of the drop of the 0.1 kg/s guess through the leak
/// (5.0e12 Pa).
golden!(
    lee_martin_pr3_5,
    "builders",
    "lee-martin-pr3.5-dt0.01-end4",
    analytic_041_leak
);
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// Without it the closed valve passes nothing before it opens at 0.15 s, so
/// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
/// the opening every node pressure stays within 24 Pa and the node 12 peak
/// moves from 1351457.51 to 1351457.80 Pa.  The t = 0 valve ΔP reads the endpoint
/// difference instead of the drop of the 0.1 kg/s guess through the leak
/// (5.0e12 Pa).
golden!(
    lee_martin_alpha0_55,
    "builders",
    "lee-martin-alpha0.55-dt0.01-end4",
    analytic_041_leak
);
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// The closed anchor valve leaked 1.2e-6 to 5.6e-6 kg/s out of the heated
/// loop; sealed, the loop keeps that gas, its pressures end 45 Pa higher
/// (at most 1.9e-5 relative), temperatures move by at most 2.0e-6 and the
/// loop flows by at most 1.3e-5 relative.  The anchor flow is 0 to rounding
/// (below 2e-21 kg/s).
golden!(
    gfr_transient_default,
    "builders",
    "gfr-transient-default",
    analytic_041_leak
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
// Measured 1.0e-12.
golden!(
    chilldown2p_default,
    "builders",
    "chilldown2p-default",
    real(REAL_TOL_FLOOR)
);
// Measured 4.1e-12.
golden!(
    chilldown2p_n4,
    "builders",
    "chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
    real(REAL_TOL_FLOOR)
);
// Measured 2.1e-13.
golden!(
    chilldown2p_n3,
    "builders",
    "chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
    real(REAL_TOL_FLOOR)
);
// Measured 5.7e-8 (.conductors.cond2.heatFlux[17]).
golden!(
    chilldown2p_subcooled,
    "builders",
    "chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
    real(2e-7)
);
/// Finding (saturation-line phase classification, listed in docs/dev/verification-record.md,
/// section 1): the inlet boundary sits at quality 0 exactly.
/// `enthalpy_pq(P, 0)` lands 1 ulp above the CoolProp value
/// (90821.36816701712 vs …709), and the adapter's reporting bundle then
/// treats the state as single-phase liquid and publishes cp / k / sound speed
/// (and so a Mach number) where TypeScript, 1 ulp inside the dome, omits
/// them.  Every solved value agrees: measured 3.5e-8
/// (`.conductors.cond2.heatRate[21]`).  Not fixed: a 1-ulp difference of two
/// EOS implementations at a phase boundary; the four reporting fields are the
/// only accepted structural differences.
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
            ..real(1e-7)
        },
    );
}
// Measured 8.6e-12.
golden!(
    chilldown2p_ttwf,
    "builders",
    "chilldown2p-n2-l6-ttwf-dt2.5-end5",
    real(REAL_TOL_FLOOR)
);
// Measured 3.7e-14.
golden!(
    chilldown2p_ttwf_front,
    "builders",
    "chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
    real(REAL_TOL_FLOOR)
);
// Measured 1.1e-12.
golden!(
    chilldown2p_nbs_sub61,
    "builders",
    "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
    real(REAL_TOL_FLOOR)
);
// Measured 1.5e-13.
golden!(
    chilldown2p_nbs_sat86,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
    real(REAL_TOL_FLOOR)
);
// Measured 5.5e-13.
golden!(
    chilldown2p_nbs_sat86_noinertia,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
    real(REAL_TOL_FLOOR)
);
/// Finding: a dome-edge bifurcation.  Through t = 75 s (sample 15) the
/// trajectories agree to 6.6e-8 (measured, `.nodes.f2.enthalpy[15]`).  The
/// hard t = 70→75 s step takes 24 outer iterations in both solvers but 387
/// Newton iterations in Rust against 448 in TypeScript (`stepNewtonIterations[14]`,
/// the one counter exempted, by exactly the measured 61); its end state is
/// inside the 6.6e-8 above.  At t = 75→80 s node f2 (quality 0.43) quenches to
/// 0.004 in TypeScript but stays at 0.38 in Rust; both runs certify the step
/// (scaled residual 8.5e-10 vs 3.3e-10).  The 7e-8 input difference (HEOS vs
/// CoolProp) selects a different branch of the non-smooth dome-edge fixed
/// point described in docs/solver-convergence.md §2.  Compared with
/// TypeScript up to the bifurcation; the whole Rust trajectory is then checked
/// on its own by [`assert_physical_trajectory`].
#[test]
fn chilldown2p_nbs_sub74() {
    let (case, rust) = check_with(
        "builders",
        "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
        Expect {
            prefix: Some(16),
            allowed_counts: &[CountAllow {
                path: ".stepNewtonIterations[14]",
                max_diff: 61.0,
                max_entries: 1,
            }],
            ..real(2e-7)
        },
    );
    assert_physical_trajectory(&case, &rust);
}

/// Checks on a Rust transient trajectory that need no reference solution:
///
/// * `converged` (every fixed step certified) and one sample per step up to
///   `settings.endTime`;
/// * pressure, temperature and density finite and positive, quality (where
///   the node is two-phase; NaN outside the dome) within [0, 1];
/// * global mass balance over the internal nodes, per step:
///   Σ V·(ρⁿ⁺¹ − ρⁿ)/Δt = Σ ṁ into the internal set − Σ ṁ out of it, with
///   the end-of-step flows.  That is the sum of the solver's backward-Euler
///   mass rows (internal branch flows cancel), so it holds to the certified
///   mass-row residual: asserted to 1e-8 of the larger boundary flow, measured
///   1.1e-10 (the t = 75→80 s step; ≤ 9e-13 on every other step).
///
/// Energy is not asserted: the result's conductor heat rates are evaluated at
/// the post-step wall state, while the certified fluid energy rows used the
/// previous outer iterate's wall coupling, and the kinetic-energy terms need
/// the branch end areas; the reported quantities close the fluid energy
/// balance only to ~1e-3 of the gross enthalpy flux on smooth steps and to
/// 29 % on the dome-crossing steps, so a balance assertion on them would test
/// the reporting, not conservation.
fn assert_physical_trajectory(case: &GoldenCase, r: &Value) {
    let cfg = &case.config;
    assert_eq!(r["converged"], Value::Bool(true), "{}: converged", case.id);
    let times: Vec<f64> = r["times"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_f64().unwrap())
        .collect();
    let end = cfg.settings.end_time.unwrap();
    assert!(
        (times[times.len() - 1] - end).abs() <= 1e-9 * end,
        "{}: trajectory ends at {} s, not {end} s",
        case.id,
        times[times.len() - 1]
    );
    let series = |v: &Value| -> Vec<f64> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| match x {
                Value::Number(n) => n.as_f64().unwrap(),
                _ => f64::NAN,
            })
            .collect()
    };
    for (id, n) in r["nodes"].as_object().unwrap() {
        for key in ["pressure", "temperature", "density"] {
            for (k, x) in series(&n[key]).iter().enumerate() {
                assert!(
                    x.is_finite() && *x > 0.0,
                    "{}: {id}.{key}[{k}] = {x}",
                    case.id
                );
            }
        }
        if let Some(q) = n.get("quality") {
            for (k, x) in series(q).iter().enumerate() {
                assert!(
                    x.is_nan() || (0.0..=1.0).contains(x),
                    "{}: {id}.quality[{k}] = {x}",
                    case.id
                );
            }
        }
    }
    let internal: Vec<(&str, f64)> = cfg
        .nodes
        .iter()
        .filter(|n| matches!(n.node_type, NodeKind::Internal))
        .map(|n| match n.volume {
            Some(Param::Value(v)) => (n.id.as_str(), v),
            _ => panic!("{}: node {} has no numeric volume", case.id, n.id),
        })
        .collect();
    let is_internal = |id: &str| internal.iter().any(|(n, _)| *n == id);
    let rho: Vec<Vec<f64>> = internal
        .iter()
        .map(|(id, _)| series(&r["nodes"][*id]["density"]))
        .collect();
    let flows: Vec<(f64, Vec<f64>)> = cfg
        .branches
        .iter()
        .filter_map(|b| {
            let sign = match (is_internal(b.from.as_str()), is_internal(b.to.as_str())) {
                (false, true) => 1.0,
                (true, false) => -1.0,
                _ => return None,
            };
            Some((sign, series(&r["branches"][b.id.as_str()]["mdot"])))
        })
        .collect();
    for n in 0..times.len() - 1 {
        let dt = times[n + 1] - times[n];
        let storage: f64 = internal
            .iter()
            .zip(&rho)
            .map(|((_, v), rho)| v * (rho[n + 1] - rho[n]) / dt)
            .sum();
        let net: f64 = flows.iter().map(|(s, m)| s * m[n + 1]).sum();
        let scale = flows
            .iter()
            .fold(0.0_f64, |a, (_, m)| a.max(m[n + 1].abs()));
        let imbalance = (storage - net).abs() / scale;
        assert!(
            imbalance <= 1e-8,
            "{}: mass imbalance {imbalance:e} of the boundary flow on step {n} (t = {} → {} s)",
            case.id,
            times[n],
            times[n + 1]
        );
    }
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
/// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
/// The valve is closed only at t = 0, the unsolved seed: without the leak
/// only its t = 0 sample moves, ṁ from the 0.1 kg/s guess to 0 and ΔP to
/// the endpoint difference (60000 Pa) from the drop of that guess through
/// the leak (5.0e12 Pa).  Step 1 moves by rounding (seg3 2.5e-9 Pa).
golden!(
    pump_startup,
    "builders",
    "pump-startup",
    analytic_041_leak
);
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
// Measured 1.0e-12.
golden!(
    cryogenic_line_chilldown_two_phase,
    "builders",
    "cryogenic-line-chilldown-two-phase",
    real(REAL_TOL_FLOOR)
);
// Measured 6.8e-12.
golden!(
    n2o_venturi,
    "builders",
    "nitrous-oxide-cavitating-venturi",
    real(REAL_TOL_FLOOR)
);
// Bit identical (measured 0).
golden!(
    n2o_venturi_steady,
    "builders",
    "nitrous-oxide-cavitating-venturi-steady",
    real(REAL_TOL_FLOOR)
);

/// The comparator tells null, NaN, +∞ and −∞ apart (the goldens spell each
/// one; `support::js_value` encodes the Rust side the same way).  The only
/// accepted cross-class pair is TypeScript `undefined` (null) against the
/// Rust NaN sentinel in a node quality series.
#[test]
fn comparator_distinguishes_non_finite_classes() {
    use serde_json::json;
    use support::js_value::to_js_value;
    assert_eq!(
        to_js_value(&vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.5]).unwrap(),
        json!(["NaN", "Infinity", "-Infinity", 1.5])
    );
    assert_eq!(to_js_value(&None::<f64>).unwrap(), Value::Null);
    let structural = |g: Value, r: Value| compare(&g, &r).structural.len();
    for (g, r) in [
        (json!({"x": ["NaN"]}), json!({"x": ["Infinity"]})),
        (json!({"x": ["Infinity"]}), json!({"x": ["-Infinity"]})),
        (json!({"x": [null]}), json!({"x": ["NaN"]})),
        (json!({"x": ["NaN"]}), json!({"x": [null]})),
        (json!({"x": ["NaN"]}), json!({"x": [1.0]})),
        (
            json!({"n": {"quality": ["NaN"]}}),
            json!({"n": {"quality": [null]}}),
        ),
    ] {
        assert_eq!(structural(g.clone(), r.clone()), 1, "{g} vs {r}");
    }
    for (g, r) in [
        (
            json!({"x": ["NaN", "Infinity", null]}),
            json!({"x": ["NaN", "Infinity", null]}),
        ),
        (
            json!({"n": {"quality": [null, 0.5]}}),
            json!({"n": {"quality": ["NaN", 0.5]}}),
        ),
    ] {
        assert_eq!(structural(g.clone(), r.clone()), 0, "{g} vs {r}");
    }
}
