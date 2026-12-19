//! Second link of the verification chain TypeScript → Rust HEOS → tabular:
//! every shipped example and golden builder option set that uses a real
//! fluid, solved once with `params.backend = "heos"` and once with
//! `"tabular"` (the default since 0.5.0), every result field compared.
//!
//! The first link, `examples_golden.rs`, holds the HEOS solves to the
//! TypeScript (CoolProp) results; this file bounds how far the tabular
//! backend moves the same solves.  Comparison rule: `support::golden::compare`
//! with HEOS in the golden's place (relative per field, against the larger
//! magnitude of the two values, with a time series judged against 1e-6 of its
//! own peak), so "max rel" here means exactly what it means in
//! `examples_golden.rs`.
//!
//! # Basis of the bounds
//!
//! Each case is asserted at about twice its measured maximum deviation,
//! rounded up to 1, 2 or 5 × 10ⁿ (`Expect::tol`; the measurement is quoted at
//! the case).  The source of the deviations is the tables' interpolation
//! error against HEOS, ≤ 1e-7 relative in T and ρ and ≤ 1e-6 in cp, μ and k
//! away from the critical band (`openflume-heos` `tests/tabular_accuracy.rs`,
//! `docs/dev/tabular-backend.md`), propagated through each network: a steady
//! solve passes it through roughly 1:1, a transient integrates it, and dome
//! crossings or switching components amplify it.  Every value is
//! deterministic (`openflume_heos::math`; table nodes are pure functions of
//! their grid indices), so the measurements hold on every platform.
//!
//! Iteration counts are recorded, not asserted equal: the tables are a
//! different (C1, not C∞) property function, so Newton paths differ.  Each
//! case prints HEOS → tabular totals (steady iterations; transient Newton and
//! outer iterations summed over the steps) and the share of backend updates
//! HEOS answered (`SolverDiagnostics::tabular`), and asserts that the
//! tabular solve converges whenever the HEOS one does.
//!
//! HEOS fallbacks are ≤ 0.4 % of the backend updates in every case but
//! `n2o_self_pressurizing_feed`, whose (P, s) flashes the tables do
//! not serve, and `messenger_dual_mode_propulsion_mercury_orbit_insertion`,
//! whose helium states the tables report as invalid cells (reasons at the
//! cases).  The
//! `invalidCell` ones of the three subcooled-LN2 builders are all at their
//! outlet boundary, P = 12519.78 Pa, just above Nitrogen's triple pressure:
//! the vapour cells of the first column of the saturation strip
//! (p_t ≤ P ≲ 1.04 p_t) fail the build-time cell-centre check, so HEOS answers
//! there (`docs/dev/tabular-backend.md`, findings).  The `outOfRange` ones are
//! PT/QT probes outside the tables (the validity-box clamps).
//!
//! Scientific tier (`required-features = ["scientific"]`); the long
//! cryogenic-line cool-down is `#[ignore]`d as in `examples_golden.rs`.

mod support;

use openflume_core::diagnostics::{
    TabularBackendDiagnostics, get_solver_diagnostics, reset_solver_diagnostics,
};
use openflume_core::fluid_assignment::set_real_fluid_backend;
use openflume_core::fluids::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
use serde_json::Value;
use support::golden::{
    GoldenCase, compare, load_model, run_case, take_energy_closure, truncate_samples,
};

/// Per-case expectation.
#[derive(Clone, Copy)]
struct Expect {
    /// Max relative deviation of any physical field, tabular vs HEOS.
    tol: f64,
    /// Compare only the first n samples: a documented dome-edge bifurcation
    /// later (reason at the call site).  The rest of the trajectory is
    /// reported, and the tabular solve must still converge.
    prefix: Option<usize>,
    /// Numbers smaller than this in magnitude count as zero in both
    /// results: the linear-solve noise on branches that carry no flow
    /// (reason at the call site).  0 compares every number.
    noise: f64,
}

const fn tol(tol: f64) -> Expect {
    Expect {
        tol,
        prefix: None,
        noise: 0.0,
    }
}

const fn prefix(tol: f64, n: usize) -> Expect {
    Expect {
        tol,
        prefix: Some(n),
        noise: 0.0,
    }
}

const fn noise(tol: f64, noise: f64) -> Expect {
    Expect {
        tol,
        prefix: None,
        noise,
    }
}

/// Zero every number of `v` below `floor` in magnitude.
fn zero_noise(v: &mut Value, floor: f64) {
    match v {
        Value::Number(n) if n.as_f64().is_some_and(|x| x.abs() < floor) => {
            *v = Value::from(0.0);
        }
        Value::Array(a) => a.iter_mut().for_each(|x| zero_noise(x, floor)),
        Value::Object(o) => o.values_mut().for_each(|x| zero_noise(x, floor)),
        _ => {}
    }
}

/// Iteration totals of a result: (steady iterations or transient Newton
/// iterations, transient outer iterations).
fn iterations(r: &Value) -> (u64, u64) {
    let sum = |k: &str| -> u64 {
        r.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_u64).sum())
            .unwrap_or(0)
    };
    let stat = |k: &str| r["stats"].get(k).and_then(Value::as_u64).unwrap_or(0);
    match r.get("iterations").and_then(Value::as_u64) {
        Some(n) => (n, 0),
        // Adaptive stepping records no per-step counters: accepted and
        // rejected steps instead.
        None if r.get("stepNewtonIterations").is_none() => (stat("steps"), stat("rejectedSteps")),
        None => (sum("stepNewtonIterations"), sum("stepOuterIterations")),
    }
}

fn solve(case: &GoldenCase, backend: PropertyBackend) -> (Value, f64, TabularBackendDiagnostics) {
    let mut c = GoldenCase {
        id: case.id.clone(),
        config: case.config.clone(),
        golden: Value::Null,
    };
    assert!(
        set_real_fluid_backend(&mut c.config, backend) > 0,
        "{}: no real fluid",
        case.id
    );
    reset_solver_diagnostics();
    let (r, ms) = run_case(&c);
    (r, ms, get_solver_diagnostics().tabular)
}

fn check(kind: &str, id: &str, e: Expect) {
    assert_eq!(DEFAULT_REAL_FLUID_BACKEND, PropertyBackend::Tabular);
    let case = load_model(kind, id);
    let (mut heos, heos_ms, heos_diag) = solve(&case, PropertyBackend::Heos);
    let (mut tab, tab_ms, diag) = solve(&case, PropertyBackend::Tabular);
    // The steady energy closure is a residual (W of imbalance at round-off
    // of a converged balance), so the two backends' values are not compared;
    // each is asserted within its bound instead.
    take_energy_closure(&format!("{id} (heos)"), &mut heos);
    take_energy_closure(&format!("{id} (tabular)"), &mut tab);
    assert!(heos_diag.is_empty(), "{id}: HEOS solve used the tables");
    if let Ok(dir) = std::env::var("TABVSHEOS_DUMP") {
        for (tag, r) in [("heos", &heos), ("tabular", &tab)] {
            std::fs::write(
                format!("{dir}/{id}.{tag}.json"),
                serde_json::to_string(r).unwrap(),
            )
            .unwrap();
        }
    }
    if e.noise > 0.0 {
        zero_noise(&mut heos, e.noise);
        zero_noise(&mut tab, e.noise);
    }
    let full = compare(&heos, &tab);
    let rep = match e.prefix {
        Some(n) => {
            let (mut h, mut t) = (heos.clone(), tab.clone());
            truncate_samples(&mut h, n);
            truncate_samples(&mut t, n);
            println!(
                "  whole trajectory (not asserted): max_rel={:.2e} at {}, {} structural",
                full.max_rel,
                full.max_rel_path,
                full.structural.len()
            );
            compare(&h, &t)
        }
        None => full,
    };
    let (hi, ho) = iterations(&heos);
    let (ti, to) = iterations(&tab);
    let pct = |a: u64, b: u64| 100.0 * (b as f64 - a as f64) / (a as f64).max(1.0);
    let fallback = 100.0 * diag.fallbacks() as f64 / (diag.lookups() as f64).max(1.0);
    let reasons: Vec<String> = diag
        .fallback_reasons()
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| format!("{k} {n}"))
        .collect();
    println!(
        "TABVSHEOS {id}: max_rel={:.2e} at {} | iterations {hi}→{ti} ({:+.1} %), outer {ho}→{to} ({:+.1} %) | lookups {} fallback {fallback:.2} % [{}] | heos {heos_ms:.0} ms, tabular {tab_ms:.0} ms | residual-noise {:.1e} | structural {}",
        rep.max_rel,
        rep.max_rel_path,
        pct(hi, ti),
        pct(ho, to),
        diag.lookups(),
        reasons.join(", "),
        rep.max_rel_residual,
        rep.structural.len(),
    );
    for s in rep.structural.iter().take(20) {
        println!("  {s}");
    }
    if heos["converged"] == Value::Bool(true) {
        assert_eq!(
            tab["converged"],
            Value::Bool(true),
            "{id}: tabular solve did not converge"
        );
    }
    assert!(
        rep.structural.is_empty(),
        "{id}: structural differences {:?}",
        rep.structural
    );
    assert!(
        rep.max_rel <= e.tol,
        "{id}: max rel {:e} at {} > {:e}",
        rep.max_rel,
        rep.max_rel_path,
        e.tol
    );
}

macro_rules! case {
    ($name:ident, $kind:literal, $id:literal, $e:expr) => {
        #[test]
        fn $name() {
            check($kind, $id, $e);
        }
    };
    ($name:ident, $kind:literal, $id:literal, $e:expr, slow) => {
        #[test]
        #[ignore = "slow: long real-fluid transient"]
        fn $name() {
            check($kind, $id, $e);
        }
    };
}

/// Every case below, as `kind/id`.
const CASES: &[&str] = &[
    "examples/spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    "examples/cryogenic-line-cooldown",
    "examples/extension-cryo-tank-vent-control-transient",
    "examples/lh2-tank-no-vent-fill",
    "examples/ln2-cooled-gas-precooler",
    "examples/n2o-self-pressurizing-feed",
    "examples/messenger-dual-mode-propulsion-mercury-orbit-insertion",
    "builders/chilldown2p-default",
    "builders/chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
    "builders/chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
    "builders/chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
    "builders/chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150",
    "builders/chilldown2p-n2-l6-ttwf-dt2.5-end5",
    "builders/chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
    "builders/chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
    "builders/chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
    "builders/chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
    "builders/chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
    "builders/cryogenic-line-chilldown-two-phase",
    "builders/nitrous-oxide-cavitating-venturi",
    "builders/nitrous-oxide-cavitating-venturi-steady",
];

/// The tier covers exactly the shipped examples and golden builders that use
/// a real fluid (default or named): a new one must get a case here, and the
/// others (analytic fluids, INCOMP coolants such as `glycol-coolant-loop`)
/// are skipped, because the backend choice does not reach them.
#[test]
fn every_real_fluid_example_and_builder_has_a_case() {
    use openflume_core::fluid_assignment::network_uses_real_fluid;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut real = Vec::new();
    for (kind, dir) in [
        ("examples", root.join("../../examples")),
        ("builders", root.join("tests/golden/builders")),
    ] {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "fn") {
                continue;
            }
            let id = path.file_stem().unwrap().to_str().unwrap().to_string();
            let parsed = openflume_core::text::parse_text(&std::fs::read_to_string(&path).unwrap());
            let config = parsed
                .config
                .unwrap_or_else(|| panic!("{id}: {:?}", parsed.errors));
            if network_uses_real_fluid(&config) {
                real.push(format!("{kind}/{id}"));
            }
        }
    }
    real.sort();
    let mut cases: Vec<String> = CASES.iter().map(|s| s.to_string()).collect();
    cases.sort();
    assert_eq!(
        real, cases,
        "real-fluid examples/builders vs the cases of this tier"
    );
}

// ── examples ────────────────────────────────────────────────────────────
// Measured 3.8e-8 (.conductors.ax6.heatFlux); 1 → 1 iterations.
case!(
    spacecraft_radiator,
    "examples",
    "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    tol(1e-7)
);
// Measured 1.4e-6 (.conductors.conv17.heatRate[11]); Newton 8712 → 8712.
case!(
    cryogenic_line_cooldown,
    "examples",
    "cryogenic-line-cooldown",
    tol(5e-6),
    slow
);
// Measured 5.9e-7 (.branches.vent.dynamicPressure[15]); Newton 924 → 922.
case!(
    cryo_tank_vent_control,
    "examples",
    "extension-cryo-tank-vent-control-transient",
    tol(2e-6)
);
// Measured 7.7e-5 (`.nodes.tankLiq.thermalConductivity[12]`); adaptive
// steps 362 → 362.  The state agrees to 1e-10 (T, P, h at that sample); the
// difference is ParaHydrogen's conductivity itself, which has a cusp near
// 23.47 K at 2.52 bar in HEOS and in CoolProp 7.2.0 alike (k(T) falls,
// rises by 3e-6 over 5 mK, falls again: the critical-enhancement term
// switching off).  The C1 table smooths it; the cusp lies close to a cell
// edge, so the cell-centre check (1e-6 on k) did not reject the cell
// (`docs/dev/tabular-backend.md`, known limitations: residual k errors near
// such cusps).  Through the wall convection that is 4.7e-5 in
// `vcsCond5.heatFlux` at samples 2–12; away from the cusp the fields agree to
// ≤ 6e-7.
case!(
    lh2_tank_no_vent_fill,
    "examples",
    "lh2-tank-no-vent-fill",
    tol(2e-4)
);
// Measured 5.3e-10 (.nodes.gas2.specificHeat); 0 → 0 iterations.
case!(
    ln2_cooled_gas_precooler,
    "examples",
    "ln2-cooled-gas-precooler",
    tol(2e-9)
);
// Measured 2.7e-11 (.nodes.chamber.specificHeat[0]); Newton 441 → 441.
// HEOS answers 92 % of the backend updates (`unsupportedInput`): the Dyer
// injector's homogeneous-equilibrium term is a (P, s) flash, which the
// tables do not serve, so most of this solve is HEOS in both runs.
case!(
    n2o_self_pressurizing_feed,
    "examples",
    "n2o-self-pressurizing-feed",
    tol(1e-10)
);
// Measured 3.8e-7 (.branches.FT1LV.dP[3221]); Newton 17254 → 17254.  The
// twelve 4.4 N thrusters do not fire, and their flow sources carry
// 1e-27 kg/s of linear-solve noise in both runs, so numbers below 1e-20
// count as zero.  HEOS answers 93 % of the backend updates: the tables
// report `invalidCell` for the helium states of this run (1.9–12 MPa,
// 220–300 K), so most of this solve is HEOS in both runs.
case!(
    messenger_dual_mode_propulsion_mercury_orbit_insertion,
    "examples",
    "messenger-dual-mode-propulsion-mercury-orbit-insertion",
    noise(1e-6, 1e-20)
);

// ── builders ────────────────────────────────────────────────────────────
// Measured 1.1e-9 (.conductors.conv3.heatFlux[1]); Newton 6684 → 6684.
case!(
    chilldown2p_default,
    "builders",
    "chilldown2p-default",
    tol(5e-9)
);
// Measured 9.8e-7 (.conductors.cond1.heatRate[8]); Newton 3386 → 3386.
case!(
    chilldown2p_n4,
    "builders",
    "chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
    tol(2e-6)
);
// Measured 8.8e-8 (.conductors.conv2.heatFlux[5]); Newton 4122 → 4122.
case!(
    chilldown2p_n3,
    "builders",
    "chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
    tol(2e-7)
);
// Dome-edge bifurcation at the t = 40→50 s step (sample 5), the step whose
// Newton count jumps (HEOS 221, tabular 269): node f2 quenches into the dome
// and the ≤ 1e-7 property difference selects a different branch of the
// non-smooth dome-edge fixed point (docs/solver-convergence.md §2), the same
// mechanism as the TypeScript-vs-HEOS bifurcation of
// `chilldown2p_nbs_sub74` in `examples_golden.rs`.  Both solves certify
// every step.  Through sample 4: measured 1.1e-7
// (`.conductors.conv2.heatFlux[1]`); whole trajectory 1.1e-1 (f2 quality
// at t = 100 s: 0.0056 vs 0.0050), Newton 2260 → 2319 (+2.6 %).
case!(
    chilldown2p_subcooled,
    "builders",
    "chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
    prefix(5e-7, 5)
);
// Measured 3.5e-8 (.conductors.cond2.heatFlux[28]); Newton 11767 → 11767.
case!(
    chilldown2p_lh2_dh,
    "builders",
    "chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150",
    tol(1e-7)
);
// Measured 3.3e-9 (.conductors.cond1.heatFlux[2]); Newton 364 → 364.
case!(
    chilldown2p_ttwf,
    "builders",
    "chilldown2p-n2-l6-ttwf-dt2.5-end5",
    tol(1e-8)
);
// Measured 5.9e-10 (.conductors.cond1.heatFlux[2]); Newton 190 → 190.
case!(
    chilldown2p_ttwf_front,
    "builders",
    "chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
    tol(2e-9)
);
// Dome-edge bifurcation at the t = 45→50 s step (sample 10), after the
// two-phase passage of node f1 (samples 8–9): HEOS certifies it in 42 Newton
// iterations, tabular in 101, and the trajectories separate (whole
// trajectory 3.3e-1 in `.conductors.conv0.heatFlux[10]`, Newton 1488 →
// 1659, +11.5 %).  Same mechanism as `chilldown2p_subcooled`.  Through
// sample 9: measured 8.2e-7 (`.nodes.f1.enthalpy[8]`).
case!(
    chilldown2p_nbs_sub61,
    "builders",
    "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
    prefix(2e-6, 10)
);
// The case that already bifurcates between TypeScript and HEOS at sample
// 15 (`examples_golden.rs`).  Against tabular the first separation is
// earlier, at the t = 35→40 s step (sample 8), right after node f1's
// two-phase sample 7 (Newton 110 → 104 on that step): 5.5e-3 at sample 8,
// then 9.8e-1 at sample 16, where f2 is two-phase in one run and liquid in
// the other; Newton 3170 → 3377 (+6.5 %).  Through sample 7: measured
// 4.2e-9.
case!(
    chilldown2p_nbs_sub74,
    "builders",
    "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
    prefix(1e-8, 8)
);
// Measured 9.6e-8 (.conductors.cond2.heatFlux[7]); Newton 1868 → 1868.
case!(
    chilldown2p_nbs_sat86,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
    tol(2e-7)
);
// Measured 1.1e-8 (.nodes.f1.enthalpy[7]); Newton 2225 → 2225.
case!(
    chilldown2p_nbs_sat86_noinertia,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
    tol(5e-8)
);
// Measured 1.1e-9 (.conductors.conv3.heatFlux[1]); Newton 6684 → 6684.
case!(
    cryogenic_line_chilldown_two_phase,
    "builders",
    "cryogenic-line-chilldown-two-phase",
    tol(5e-9)
);
// Measured 2.0e-5 (`.nodes.c3.quality[1]`); Newton 43 → 43.  c3 sits just
// inside the dome at quality 8.8e-5: the enthalpies agree to 7e-9 relative
// (7.8e-4 J/kg), which is 2e-9 absolute in quality and 2e-5 of that small
// quality.  Every other field: ≤ 1.5e-8.
case!(
    n2o_venturi,
    "builders",
    "nitrous-oxide-cavitating-venturi",
    tol(5e-5)
);
// Measured 1.5e-8 (.nodes.outlet.internalEnergy); 1 → 1 iterations.
case!(
    n2o_venturi_steady,
    "builders",
    "nitrous-oxide-cavitating-venturi-steady",
    tol(5e-8)
);
