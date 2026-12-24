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
//! * cases with fluid–solid convection ties: the 0.4.1 solver certified
//!   their steps with wall heat outside the fluid balances (#89), so each is
//!   held to its largest temperature deviation from the golden
//!   ([`GoldenMove`]), with the evidence at the call site.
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
    /// A golden that carries the outer-iteration error of the 0.4.1 solver's
    /// fluid–solid ties (#89): asserted on its temperatures, with the
    /// evidence at the call site.
    moved: Option<GoldenMove>,
    /// Edit of the shipped example back to the config the golden was
    /// solved on (with the reason at the call site).
    config_patch: Option<fn(&mut NetworkConfig)>,
}

/// A golden case moved by a deliberate solver change (#89: fluid balances
/// read tied solid walls through their linearized response).  The 0.4.1
/// result certified steps whose fluid balances had not received the wall
/// heat; the field-by-field relative rule cannot hold against it, so the case
/// is held to the largest temperature deviation from the golden \[K\] over
/// every fluid and solid temperature, about twice the measured move rounded
/// up to 1, 2 or 5 × 10ⁿ.  Structural differences are still asserted, except
/// a sample whose node moved across the dome edge ([`moved_across_the_dome_edge`]);
/// iteration counters, which the change moves on every step, are reported.
/// Evidence per case at the call site and in docs/dev/verification-record.md.
#[derive(Clone, Copy)]
struct GoldenMove {
    max_temperature_k: f64,
}

/// A structural difference of one sample whose node is two-phase in one
/// result and single-phase in the other: its phase label, its quality, and
/// the single-phase reporting fields (cp, k, sound speed, Mach) present in one
/// and absent in the other.
fn moved_across_the_dome_edge(difference: &str) -> bool {
    difference.starts_with("non-finite ")
        || (difference.starts_with("string ") && difference.contains(".phase["))
}

/// `e` with the golden-move exemption `max_temperature_k` (see [`GoldenMove`]).
const fn moved(e: Expect, max_temperature_k: f64) -> Expect {
    Expect {
        moved: Some(GoldenMove { max_temperature_k }),
        ..e
    }
}

/// Largest |golden − rust| \[K\] over the `temperature` of every node and
/// solid node, steady (scalar) or transient (series).
fn max_temperature_deviation(golden: &Value, rust: &Value) -> (f64, String) {
    let mut worst = (0.0_f64, String::new());
    for group in ["nodes", "solidNodes"] {
        let Some(g) = golden[group].as_object() else {
            continue;
        };
        for (id, gn) in g {
            let (gt, rt) = (&gn["temperature"], &rust[group][id]["temperature"]);
            let pairs: Vec<(Option<f64>, Option<f64>)> = match (gt, rt) {
                (Value::Array(a), Value::Array(b)) => a
                    .iter()
                    .zip(b)
                    .map(|(x, y)| (x.as_f64(), y.as_f64()))
                    .collect(),
                _ => vec![(gt.as_f64(), rt.as_f64())],
            };
            for (k, (x, y)) in pairs.into_iter().enumerate() {
                if let (Some(x), Some(y)) = (x, y)
                    && (x - y).abs() > worst.0
                {
                    worst = ((x - y).abs(), format!(".{group}.{id}.temperature[{k}]"));
                }
            }
        }
    }
    worst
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
    moved: None,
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

/// Exemption: the 0.4.1 goldens solve nitrous oxide with μ = 0 (CoolProp has
/// no N₂O transport models); `openflume-heos` adds the NISTIR 8209 ones. The
/// nodes gain `viscosity` and `thermalConductivity` and the Reynolds numbers
/// turn finite. No other field moves: the venturi and area-change models do
/// not read μ, so the cases keep `REAL_TOL_FLOOR`.
const N2O_TRANSPORT: Expect = Expect {
    allowed_structural: &[".viscosity", ".thermalConductivity", ".reynolds"],
    ..real(REAL_TOL_FLOOR)
};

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
        .filter(|s| !(e.moved.is_some() && moved_across_the_dome_edge(s)))
        .collect();
    assert!(
        unexpected.is_empty(),
        "{id}: structural differences {unexpected:?}"
    );
    if let Some(m) = e.moved {
        let (dt, at) = max_temperature_deviation(&golden_result, &rust);
        println!("  golden move (#89): max |ΔT| = {dt:.3e} K at {at}");
        assert!(
            dt <= m.max_temperature_k,
            "{id}: temperature deviation {dt} K at {at} > {} K",
            m.max_temperature_k
        );
        return (case, rust_full);
    }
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
    ($name:ident, $kind:literal, $id:literal, moved($e:expr, $k:expr)) => {
        #[test]
        fn $name() {
            check_with($kind, $id, moved($e, $k));
        }
    };
    ($name:ident, $kind:literal, $id:literal, moved($e:expr, $k:expr), slow) => {
        #[test]
        #[ignore = "slow: long real-fluid transient"]
        fn $name() {
            check_with($kind, $id, moved($e, $k));
        }
    };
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
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-10 the 0.5.2 solver and this one agree to 1.6e-9 K; the
// golden's tolerance leaves the 0.5.2 result 9.7e-8 K from its own
// 1e-10 solution and this one 3.7e-10 K.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 2.2e-4 W
// to 2.7e-12 W.  Measured move 9.9e-8 K (`.nodes.f2.temperature`).
golden!(
    heated_pipe_radiating_wall,
    "examples",
    "heated-pipe-with-radiating-wall-conjugate-ht",
    moved(ANALYTIC, 2e-7)
);
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 4.2e-10 K; the
// golden's tolerance leaves the 0.5.2 result 1.8e-5 K from its own
// 1e-12 solution and this one 1.1e-5 K.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 1.5e-3 W
// to 2.0e-11 W.  Measured move 7.0e-6 K (`.nodes.c1.temperature`).
golden!(
    water_water_hx,
    "examples",
    "water-water-counterflow-heat-exchanger",
    moved(ANALYTIC, 2e-5)
);
golden!(tank_blowdown, "examples", "tank-blowdown", analytic);
golden!(
    capillary_circuit,
    "examples",
    "capillary-circuit-stop-plus-trigger-valve",
    analytic
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// Without it the closed valve passes nothing before it opens at 0.15 s, so
// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
// the opening every node pressure stays within 24 Pa and the node 12 peak
// moves from 1689631.73 to 1689631.57 Pa.  The t = 0 valve ΔP reads the endpoint
// difference instead of the drop of the 0.1 kg/s guess through the leak
// (5.0e12 Pa).
golden!(
    entrapped_air_line,
    "examples",
    "entrapped-air-line",
    analytic_041_leak
);
// Golden move (#89), group A: the golden carries outer-iteration error.
// Neither solver converges this case at 1e-10; at the golden's tolerance the
// largest wall heat a fluid balance missed at the final outer iteration
// falls from 2.8e-3 W to 8e-12 W and the result moves by 3.6e-8 relative.
// Measured move 1.6e-5 K (`.nodes.chamberCoolant.temperature`).
golden!(
    lox_rp1_thruster_combustor,
    "examples",
    "lox-rp-1-thruster-combustor",
    moved(ANALYTIC, 5e-5)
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
///
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-11 the 0.5.2 solver and this one agree to 1.9e-9 K; the golden's
/// tolerance leaves the 0.5.2 result 18.8 µK from its own 1e-11 solution
/// and this one 0.32 µK.  The largest wall heat a fluid balance missed at a
/// step's final outer iteration falls from 12 mW to 1.6e-11 W.  Measured
/// move 18.8 µK (`.nodes.chamberCoolant.temperature[2]`).
#[cfg(feature = "scientific")]
#[test]
fn lox_rp1_thruster_transient() {
    check_with(
        "examples",
        "lox-rp-1-thruster-transient-startup",
        moved(ANALYTIC, 5e-5),
    );
}
// Golden move (#89), group A: the golden carries outer-iteration error.
// The 0.5.2 solver does not converge this case at 1e-12; at 1e-10 it is
// 0.55 mK from this solver, which gives the same result at 1e-6 and 1e-10
// (to 3e-12 K) while the 0.5.2 result moves 5.9 mK between them.  The worst
// node closure improves from 1.6e-5 to 8.0e-7 and the largest wall heat a
// fluid balance missed falls from 0.95 W to 4e-9 W.  Measured move 6.4 mK (`.nodes.condOut.temperature`).
golden!(
    spacecraft_radiator,
    "examples",
    "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    moved(real(2e-9), 2e-2)
);
// Golden move (#89), group A: the golden carries outer-iteration error.
// The golden's first step certified before its fluid received the wall
// heat (the 0.5.2 result moves 6.3 K between tolerance 1e-6 and 1e-10);
// this solver at 1e-10 is 0.07 mK from the 0.5.2 solver at 1e-12, and at
// 1e-12 the two are bit identical.  Measured move 6.2 K (`.nodes.n1.temperature[1]`).
golden!(
    cryogenic_line_cooldown,
    "examples",
    "cryogenic-line-cooldown",
    moved(real(5e-10), 20.0),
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
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// Without it the closed valve passes nothing before it opens at 0.15 s, so
// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
// the opening every node pressure stays within 24 Pa and the node 12 peak
// moves from 1689631.73 to 1689631.57 Pa.  The t = 0 valve ΔP reads the endpoint
// difference instead of the drop of the 0.1 kg/s guess through the leak
// (5.0e12 Pa).
golden!(
    lee_martin_default,
    "builders",
    "lee-martin-default",
    analytic_041_leak
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// Without it the closed valve passes nothing before it opens at 0.15 s, so
// the line holds 101350 Pa instead of filling by up to 133 Pa (step 1); after
// the opening every node pressure stays within 15 Pa and the node 12 peak
// moves from 1900854.61 to 1900856.19 Pa.  The t = 0 valve ΔP reads the endpoint
// difference instead of the drop of the 0.1 kg/s guess through the leak
// (5.0e12 Pa).
golden!(
    lee_martin_dt0_003,
    "builders",
    "lee-martin-dt0.003-end4",
    analytic_041_leak
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// Without it the closed valve passes nothing before it opens at 0.15 s, so
// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
// the opening every node pressure stays within 24 Pa and the node 12 peak
// moves from 1689631.73 to 1689631.57 Pa.  The t = 0 valve ΔP reads the endpoint
// difference instead of the drop of the 0.1 kg/s guess through the leak
// (5.0e12 Pa).
golden!(
    lee_martin_dt0_01,
    "builders",
    "lee-martin-dt0.01-end4",
    analytic_041_leak
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// Without it the closed valve passes nothing before it opens at 0.15 s, so
// the line holds 101350 Pa instead of filling by up to 26 Pa (step 1); after
// the opening every node pressure stays within 12 Pa and the node 12 peak
// moves from 582628.19 to 582628.22 Pa.  The t = 0 valve ΔP reads the endpoint
// difference instead of the drop of the 0.1 kg/s guess through the leak
// (5.0e12 Pa).
golden!(
    lee_martin_pr3_5,
    "builders",
    "lee-martin-pr3.5-dt0.01-end4",
    analytic_041_leak
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// Without it the closed valve passes nothing before it opens at 0.15 s, so
// the line holds 101350 Pa instead of filling by up to 40 Pa (step 1); after
// the opening every node pressure stays within 24 Pa and the node 12 peak
// moves from 1351457.51 to 1351457.80 Pa.  The t = 0 valve ΔP reads the endpoint
// difference instead of the drop of the 0.1 kg/s guess through the leak
// (5.0e12 Pa).
golden!(
    lee_martin_alpha0_55,
    "builders",
    "lee-martin-alpha0.55-dt0.01-end4",
    analytic_041_leak
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// The closed anchor valve leaked 1.2e-6 to 5.6e-6 kg/s out of the heated
// loop; sealed, the loop keeps that gas, its pressures end 45 Pa higher
// (at most 1.9e-5 relative), temperatures move by at most 2.0e-6 and the
// loop flows by at most 1.3e-5 relative.  The anchor flow is 0 to rounding
// (below 2e-21 kg/s).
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
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-12 the 0.5.2 solver and this one agree to 1.2e-8 K; the
/// golden's tolerance leaves the 0.5.2 result 21.5 mK from its own
/// 1e-12 solution and this one 0.78 mK.  The largest wall heat a fluid
/// balance missed at a step's final outer iteration falls from 9.8 W
/// to 8e-11 W.  Measured move 21.6 mK (`.nodes.f14.temperature[27]`).
/// Chilldown times per station move by at most 0.4 ms against the 0.5.2
/// solver at 1e-12 (the two agree to 1e-8 s at 1e-12).
#[test]
fn chilldown_default() {
    check_with(
        "builders",
        "chilldown-default",
        moved(
            Expect {
                tol: ANALYTIC_AMPLIFIED_TOL,
                ..ANALYTIC
            },
            5e-2,
        ),
    );
}
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-12 the 0.5.2 solver and this one agree to 9.3e-9 K; the
/// golden's tolerance leaves the 0.5.2 result 16.3 mK from its own
/// 1e-12 solution and this one 0.082 mK.  The largest wall heat a fluid
/// balance missed at a step's final outer iteration falls from 13.5 W
/// to 4e-11 W.  Measured move 16.3 mK (`.nodes.f14.temperature[75]`).
/// Chilldown times per station move by at most 0.4 ms against the 0.5.2
/// solver at 1e-12 (the two agree to 1e-8 s at 1e-12).
#[test]
fn chilldown_n15_dt1() {
    check_with(
        "builders",
        "chilldown-n15-dt1-end300",
        moved(
            Expect {
                tol: ANALYTIC_AMPLIFIED_TOL,
                ..ANALYTIC
            },
            5e-2,
        ),
    );
}
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-12 the 0.5.2 solver and this one agree to 1.5e-8 K; the
/// golden's tolerance leaves the 0.5.2 result 52.3 mK from its own
/// 1e-12 solution and this one 0.039 mK.  The largest wall heat a fluid
/// balance missed at a step's final outer iteration falls from 22.6 W
/// to 8e-11 W.  Measured move 52.3 mK (`.nodes.f14.temperature[99]`).
/// Chilldown times per station move by at most 0.4 ms against the 0.5.2
/// solver at 1e-12 (the two agree to 1e-8 s at 1e-12).
#[test]
fn chilldown_n15_p3e6() {
    check_with(
        "builders",
        "chilldown-n15-p3e6-dt2-end200",
        moved(
            Expect {
                tol: ANALYTIC_AMPLIFIED_TOL,
                ..ANALYTIC
            },
            0.2,
        ),
    );
}
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-12 the 0.5.2 solver and this one agree to 2.0e-8 K; the
/// golden's tolerance leaves the 0.5.2 result 14.8 mK from its own
/// 1e-12 solution and this one 0.064 mK.  The largest wall heat a fluid
/// balance missed at a step's final outer iteration falls from 17.5 W
/// to 6e-11 W.  Measured move 14.8 mK (`.nodes.f9.temperature[77]`).
/// Chilldown times per station move by at most 0.4 ms against the 0.5.2
/// solver at 1e-12 (the two agree to 1e-8 s at 1e-12).
#[test]
fn chilldown_n10_fixed() {
    check_with(
        "builders",
        "chilldown-n10-fixed-dt1-end200",
        moved(
            Expect {
                tol: ANALYTIC_AMPLIFIED_TOL,
                ..ANALYTIC
            },
            5e-2,
        ),
    );
}
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-12 the 0.5.2 solver and this one agree to 2.0e-9 K; the
/// golden's tolerance leaves the 0.5.2 result 7.7 mK from its own
/// 1e-12 solution and this one 0.96 mK.  The largest wall heat a fluid
/// balance missed at a step's final outer iteration falls from 14.8 W
/// to 6e-11 W.  Measured move 7.8 mK (`.solidNodes.s9.temperature[27]`).
/// Chilldown times per station move by at most 0.4 ms against the 0.5.2
/// solver at 1e-12 (the two agree to 1e-8 s at 1e-12).
#[test]
fn chilldown_n10_adaptive() {
    check_with(
        "builders",
        "chilldown-n10-adaptive-end200",
        moved(
            Expect {
                tol: ANALYTIC_AMPLIFIED_TOL,
                ..ANALYTIC
            },
            2e-2,
        ),
    );
}
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 2.5e-8 K; the
// golden's tolerance leaves the 0.5.2 result 60.3 mK from its own
// 1e-12 solution and this one 57.8 mK.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 38 W
// to 0.42 W.  Measured move 6.0 mK (`.solidNodes.s0.temperature[99]`).
// Chilldown times per station agree to 4e-8 s at 1e-12.
golden!(
    chilldown2p_default,
    "builders",
    "chilldown2p-default",
    moved(real(REAL_TOL_FLOOR), 2e-2)
);
/// Golden move (#89), group C: a step with two self-consistent states.
/// Through t = 120 s (sample 8) the 0.5.2 solver and this one agree to
/// 2.5e-8 K at 1e-12, and the golden carries outer-iteration error (20.8 K
/// from that solution).  At the t = 120→135 s step both certify settled
/// states 699 mK apart, unchanged from 1e-12 to 1e-14 (the dome-edge fixed
/// point of docs/solver-convergence.md §2).  Compared through sample 8,
/// measured move 21 K (`.nodes.f3.temperature[6]`); the whole run certifies.
#[test]
fn chilldown2p_n4() {
    let (case, rust) = check_with(
        "builders",
        "chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
        Expect {
            prefix: Some(9),
            ..moved(real(REAL_TOL_FLOOR), 50.0)
        },
    );
    assert_eq!(
        rust["converged"],
        Value::Bool(true),
        "{}: converged",
        case.id
    );
}
/// Golden move (#89), group C: a step with two self-consistent states.
/// Through t = 110 s (sample 11) the 0.5.2 solver and this one agree to
/// 2.5e-8 K at 1e-12, and the golden carries outer-iteration error (6.6 K
/// from that solution).  At the t = 110→120 s step both solvers certify,
/// with their wall ties settled (missed wall heat ~1e-7 W), states 517 mK
/// apart, unchanged from 1e-12 to 1e-14: the non-smooth dome-edge fixed
/// point of docs/solver-convergence.md §2.  Compared through sample 11,
/// measured move 6.6 K (`.solidNodes.s2.temperature[10]`); the whole run certifies.
#[test]
fn chilldown2p_n3() {
    let (case, rust) = check_with(
        "builders",
        "chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
        Expect {
            prefix: Some(12),
            ..moved(real(REAL_TOL_FLOOR), 20.0)
        },
    );
    assert_eq!(
        rust["converged"],
        Value::Bool(true),
        "{}: converged",
        case.id
    );
}
// Measured 5.7e-8 (.conductors.cond2.heatFlux[17]).
/// Golden move (#89), group D: steps without a reachable fixed point.
/// Through t = 40 s (sample 4) the 0.5.2 solver and this one agree to
/// 3.6e-8 K at 1e-12, and the golden carries outer-iteration error (5.9 K
/// from that solution).  The t = 40→50 s step and the t = 90→110 s steps
/// never close their wall-tie energy balance at any tolerance from 1e-5 to
/// 1e-12 or relaxation from 0.3 to 0.9; t = 90→100 s is an exact limit cycle
/// of the outer iteration in the 0.5.2 solver and in this one.  They report
/// non-converged.  Compared through sample 4, measured move 5.9 K (`.solidNodes.s1.temperature[4]`); the whole
/// trajectory is checked on its own.
#[test]
fn chilldown2p_subcooled() {
    let (case, rust) = check_with(
        "builders",
        "chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
        Expect {
            // The run reports non-converged (asserted below).
            allowed_structural: &["bool .converged"],
            prefix: Some(5),
            ..moved(real(REAL_TOL_FLOOR), 20.0)
        },
    );
    assert_physical_trajectory(&case, &rust, false);
}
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
///
/// Golden move (#89), group A: the golden carries outer-iteration error.
/// At 1e-12 the 0.5.2 solver and this one agree to 6.0 mK (chilldown times
/// to 0.8 ms); the golden's tolerance leaves the 0.5.2 result 12.9 K from its
/// own 1e-12 solution and this one 0.31 K.  The largest wall heat a fluid
/// balance missed at a step's final outer iteration falls from 7.9 kW to
/// 67 W.  Measured move 13.0 K (`.nodes.f2.temperature[12]`).
#[test]
fn chilldown2p_lh2_dh() {
    check_with(
        "builders",
        "chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150",
        moved(
            Expect {
                allowed_structural: &[
                    "extra in rust: .nodes.f0.specificHeat",
                    "extra in rust: .nodes.f0.thermalConductivity",
                    "extra in rust: .nodes.f0.speedOfSound",
                    "extra in rust: .branches.pipe0.mach",
                ],
                ..real(1e-7)
            },
            50.0,
        ),
    );
}
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 0.12 mK; the
// golden's tolerance leaves the 0.5.2 result 5.2 K from its own
// 1e-12 solution and this one 1.0 K.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 2.3 kW
// to 92 W.  Measured move 5.2 K (`.nodes.f1.temperature[1]`).
golden!(
    chilldown2p_ttwf,
    "builders",
    "chilldown2p-n2-l6-ttwf-dt2.5-end5",
    moved(real(REAL_TOL_FLOOR), 20.0)
);
// Golden move (#89).  Not a tolerance effect: at step 1 the 0.5.2 solver
// and this one both settle their wall ties (largest missed wall heat
// 1.5e-5 W and 5.4e-6 W at 1e-12) and land 420 mK apart, unchanged from
// 1e-12 to 1e-14 and with `certifyAfterCoupling`.  At the golden's
// tolerance the 0.5.2 step missed 1.05 kW of wall heat, this one 18.9 W.
// The step has more than one self-consistent state; the three samples are
// held to twice the measured move, 0.55 K (`.solidNodes.s2.temperature[2]`), rounded up.
golden!(
    chilldown2p_ttwf_front,
    "builders",
    "chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
    moved(real(REAL_TOL_FLOOR), 2.0)
);
/// Golden move (#89), group D: steps without a reachable fixed point.
/// Through t = 35 s (sample 7) the 0.5.2 solver and this one agree to
/// 9.6e-9 K at 1e-12 (the golden is 2.6 K from that solution).  From the
/// t = 35→40 s step, where node f1 crosses the dome edge, the outer
/// iteration contracts until the inner Newton loses convergence, and no
/// attempt closes the wall-tie energy balance at any tolerance from 1e-5 to
/// 1e-12 or relaxation from 0.3 to 0.9; those steps report non-converged.
/// Compared through sample 7, measured move 0.89 K (`.nodes.f1.temperature[1]`); the whole trajectory is
/// checked on its own.
#[test]
fn chilldown2p_nbs_sub61() {
    let (case, rust) = check_with(
        "builders",
        "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
        Expect {
            // The run reports non-converged (asserted below).
            allowed_structural: &["bool .converged"],
            prefix: Some(8),
            ..moved(real(REAL_TOL_FLOOR), 2.0)
        },
    );
    assert_physical_trajectory(&case, &rust, false);
}
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 9.2e-9 K; the
// golden's tolerance leaves the 0.5.2 result 1.6 K from its own
// 1e-12 solution and this one 0.87 K.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 140 W
// to 63 W.  Measured move 0.75 K (`.nodes.f1.temperature[1]`).
golden!(
    chilldown2p_nbs_sat86,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
    moved(real(REAL_TOL_FLOOR), 2.0)
);
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 8.2e-9 K; the
// golden's tolerance leaves the 0.5.2 result 1.5 K from its own
// 1e-12 solution and this one 0.76 K.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 149 W
// to 60 W.  Measured move 0.73 K (`.nodes.f1.temperature[1]`).
golden!(
    chilldown2p_nbs_sat86_noinertia,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
    moved(real(REAL_TOL_FLOOR), 2.0)
);
/// Golden move (#89), group D: steps without a reachable fixed point.
/// Through t = 30 s (sample 6) the 0.5.2 solver and this one agree to
/// 8.8e-9 K at 1e-12 (the golden is 2.1 K from that solution).  The
/// t = 30→35, 35→40, 70→75 and 75→80 s steps, at the dome edge, never close
/// their wall-tie energy balance at any tolerance from 1e-5 to 1e-12 or
/// relaxation from 0.3 to 0.9, and report non-converged.  Between the 0.4.1
/// and 0.5.2 solvers the same case bifurcates at t = 75→80 s, where node f2
/// (quality 0.43) quenches in one and not the other (docs/solver-convergence.md
/// §2).  Compared through sample 6, measured move 0.85 K (`.nodes.f1.temperature[1]`); the whole
/// trajectory is checked on its own.
#[test]
fn chilldown2p_nbs_sub74() {
    let (case, rust) = check_with(
        "builders",
        "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
        Expect {
            // The run reports non-converged (asserted below).
            allowed_structural: &["bool .converged"],
            prefix: Some(7),
            ..moved(real(REAL_TOL_FLOOR), 2.0)
        },
    );
    assert_physical_trajectory(&case, &rust, false);
}

/// Checks on a Rust transient trajectory that need no reference solution:
///
/// * `converged` as stated at the call site (every fixed step certified, or
///   the documented steps without a reachable fixed point reporting
///   non-converged) and one sample per step up to `settings.endTime`;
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
fn assert_physical_trajectory(case: &GoldenCase, r: &Value, converged: bool) {
    let cfg = &case.config;
    assert_eq!(
        r["converged"],
        Value::Bool(converged),
        "{}: converged",
        case.id
    );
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
/// Golden move (#91): from t = 25.7 s on the orifice flow falls below
/// MASS_ROW_REF_FLOW (1e-3 kg/s), where the finite-difference step of the
/// ṁ column scales with the flow (1e-3·F instead of 1e-6 kg/s), so the
/// Newton iterates of the last equalization steps differ and stop at a
/// different point inside the step tolerance (1e-8).  Measured: the tank
/// states move by at most 5.1e-11 relative (`.nodes.tank1.density`) and the
/// flow series of `o` and the anchor ΔP by at most 2.6e-9 of their own peak
/// (`.branches.o.mach`), against 3.1e-7 (states) and 4.0e-6 of peak (ṁ)
/// between either solver at 1e-8 and the solution at tolerance 1e-12, where
/// the two agree to 1.7e-14.  Those series cross to round-off of a zero
/// flow, so they are judged against their peak (φ = 1); bar 5e-9, twice the
/// measured flow move rounded up.  The Newton count of 39 steps differs by
/// up to 3 (6549 → 6446 in total) and one step takes 2 outer iterations
/// instead of 1.  Mass per step is conserved by both to 6.3e-8 kg.
#[test]
fn sanity_tank_equalization() {
    check_with(
        "builders",
        "sanity-tank-equalization",
        Expect {
            tol: 5e-9,
            allowed_counts: &[
                CountAllow {
                    path: ".stepNewtonIterations[",
                    max_diff: 3.0,
                    max_entries: 39,
                },
                CountAllow {
                    path: ".stepOuterIterations[",
                    max_diff: 1.0,
                    max_entries: 1,
                },
            ],
            series_floor: Some(SeriesFloor {
                paths: &[
                    "/branches/o/mdot",
                    "/branches/o/massFlux",
                    "/branches/o/velocity",
                    "/branches/o/volumetricFlow",
                    "/branches/o/reynolds",
                    "/branches/o/mach",
                    "/branches/o/dynamicPressure",
                    "/branches/o/dP",
                    "/branches/anchor_flow/dP",
                ],
                phi: 1.0,
            }),
            ..ANALYTIC
        },
    );
}
golden!(
    sanity_conduction_ladder,
    "builders",
    "sanity-conduction-ladder-cooldown",
    analytic
);
// On the 0.4.1 closed-valve leak ([`with_the_0_4_1_closed_valve_leak`]).
// The valve is closed only at t = 0, the unsolved seed: without the leak
// only its t = 0 sample moves, ṁ from the 0.1 kg/s guess to 0 and ΔP to
// the endpoint difference (60000 Pa) from the drop of that guess through
// the leak (5.0e12 Pa).  Step 1 moves by rounding (seg3 2.5e-9 Pa).
golden!(pump_startup, "builders", "pump-startup", analytic_041_leak);
/// Golden move (#89), group B: the golden's first step is certified before
/// its fluid received the wall heat.  At step 1 the five convection ties
/// carry 0.2348 W into `air_mid`, whose enthalpy the golden leaves unchanged;
/// that 0.233 mK error is the same at tolerance 1e-12, 1e-13 and 1e-14, as
/// the 0.5.2 settle test never sees the wall heat of that step.  Here the
/// step closes: ṁ·Δh against the conductor heat, asserted to 1e-3 of it
/// (measured 7.3e-7, the gas storage term V·ρ·Δu/Δt the check omits).  Every
/// later sample follows; measured move 0.234 mK (`.nodes.air_mid.temperature[1]`).
#[test]
fn gfssp_ex13_conduction_rod() {
    let (_, r) = check_with(
        "builders",
        "gfssp-ex13-conduction-rod",
        moved(ANALYTIC, 5e-4),
    );
    let q: f64 = ["c_s0_air", "c_s1_air", "c_s2_air", "c_s3_air", "c_s4_air"]
        .iter()
        .map(|c| r["conductors"][c]["heatRate"][1].as_f64().unwrap())
        .sum();
    let h = |n: &str| r["nodes"][n]["enthalpy"][1].as_f64().unwrap();
    let mdot = r["branches"]["b_air_out"]["mdot"][1].as_f64().unwrap();
    let gain = mdot * (h("air_mid") - h("air_in"));
    assert!(
        (gain - q).abs() <= 1e-3 * q,
        "step 1: ṁ·Δh {gain} W against {q} W"
    );
}
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 1.4e-7 K; the
// golden's tolerance leaves the 0.5.2 result 1.4 mK from its own
// 1e-12 solution and this one 0.025 mK.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 0.40 W
// to 5e-12 W.  Measured move 1.4 mK (`.nodes.c1.temperature[24]`).
golden!(
    gfssp_n2_n2_hx,
    "builders",
    "gfssp-n2-n2-counterflow-hx",
    moved(ANALYTIC, 5e-3)
);
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 4.2e-10 K; the
// golden's tolerance leaves the 0.5.2 result 1.8e-5 K from its own
// 1e-12 solution and this one 1.1e-5 K.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 1.5e-3 W
// to 2.0e-11 W.  Measured move 7.0e-6 K (`.nodes.c1.temperature`).
golden!(
    gfssp_ex5_water_hx,
    "builders",
    "gfssp-ex5-water-water-hx",
    moved(ANALYTIC, 2e-5)
);
// Golden move (#89), group A: the golden carries outer-iteration error.
// At 1e-12 the 0.5.2 solver and this one agree to 2.5e-8 K; the
// golden's tolerance leaves the 0.5.2 result 60.3 mK from its own
// 1e-12 solution and this one 57.8 mK.  The largest wall heat a fluid
// balance missed at a step's final outer iteration falls from 38 W
// to 0.42 W.  Measured move 6.0 mK (`.solidNodes.s0.temperature[99]`).
// Chilldown times per station agree to 4e-8 s at 1e-12.
golden!(
    cryogenic_line_chilldown_two_phase,
    "builders",
    "cryogenic-line-chilldown-two-phase",
    moved(real(REAL_TOL_FLOOR), 2e-2)
);
// Measured 6.8e-12 (`N2O_TRANSPORT`).
#[test]
fn n2o_venturi() {
    check_with(
        "builders",
        "nitrous-oxide-cavitating-venturi",
        N2O_TRANSPORT,
    );
}

// Bit identical (measured 0; `N2O_TRANSPORT`).
#[test]
fn n2o_venturi_steady() {
    check_with(
        "builders",
        "nitrous-oxide-cavitating-venturi-steady",
        N2O_TRANSPORT,
    );
}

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
