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
//! not serve (reason at the case).  The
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
    /// Series held to an absolute difference scaled to their HEOS peak,
    /// |tabular_i − heos_i| ≤ `tol` · max_j |heos_j|, instead of the relative
    /// rule (reason at the call site); taken out of the main comparison.
    peak_scaled: Option<PeakScaled>,
    /// A surface heat held to the zone-temperature accuracy of the tables
    /// (reason at the call site); taken out of the main comparison.
    film_heat: Option<FilmHeat>,
    /// Elements held on a saturation line by a tank (JSON pointers, e.g.
    /// `/nodes/runLiquid`): their phase label and the properties that are
    /// undefined or switch branch at the line (quality, c_p, c_v, sound
    /// speed, thermal conductivity, and the Reynolds and Mach numbers and
    /// drawn quality of the branches that carry the stream) are dropped from
    /// both results, since
    /// which side of the line the last bit of h falls on differs between
    /// the backends.  Every other field is compared.
    dome_edge: &'static [&'static str],
}

#[derive(Clone, Copy)]
struct PeakScaled {
    /// JSON pointers of the series (e.g. `/conductors/c1/heatFlux`); a `*`
    /// segment stands for every key of that object.
    paths: &'static [&'static str],
    /// Bar on |tabular_i − heos_i| / max_j |heos_j| (dimensionless).
    tol: f64,
}

/// A tank's surface heat q_i = (hA)_i·(T_zone,i − T_s,i) held per sample to
/// |tabular_i − heos_i| ≤ (hA)_i·δT_i + `tol`·|heos_i|, where
/// δT_i = `t_rel`·T_zone,i is the documented temperature accuracy of the
/// tables and (hA)_i = |q_i|/|T_zone,i − T_s,i| comes from the HEOS result.
#[derive(Clone, Copy)]
struct FilmHeat {
    /// JSON pointer of the tank (e.g. `/tanks/runTank`).
    tank: &'static str,
    /// The heat series in the tank (`qLiquidSide` or `qVaporSide`).
    heat: &'static str,
    /// JSON pointer of the zone's node (e.g. `/nodes/runLiquid`).
    zone: &'static str,
    /// Relative temperature accuracy of the tables (dimensionless).
    t_rel: f64,
}

/// Takes the series of `fh` out of both results and returns the largest
/// |tabular_i − heos_i| over its per-sample bar, with the sample index.
fn take_film_heat(
    id: &str,
    fh: FilmHeat,
    tol: f64,
    heos: &mut Value,
    tab: &mut Value,
) -> (f64, usize) {
    let series = |v: &Value, p: &str| -> Vec<f64> {
        v.pointer(p)
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("{id}: series {p} missing"))
            .iter()
            .map(|x| {
                x.as_f64()
                    .unwrap_or_else(|| panic!("{id}: {p} non-numeric"))
            })
            .collect()
    };
    let path = format!("{}/{}", fh.tank, fh.heat);
    let t_zone = series(heos, &format!("{}/temperature", fh.zone));
    let t_s = series(heos, &format!("{}/surfaceTemperature", fh.tank));
    let h = series(heos, &path);
    let t = series(tab, &path);
    assert_eq!(h.len(), t.len(), "{id}: series {path} length");
    for v in [&mut *heos, &mut *tab] {
        v.pointer_mut(&path).map(Value::take);
    }
    let mut worst = (0.0_f64, 0);
    for i in 0..h.len() {
        let dt = t_zone[i] - t_s[i];
        let ha = if dt == 0.0 {
            0.0
        } else {
            h[i].abs() / dt.abs()
        };
        let bar = ha * fh.t_rel * t_zone[i] + tol * h[i].abs();
        let d = (h[i] - t[i]).abs();
        let r = if bar > 0.0 {
            d / bar
        } else if d == 0.0 {
            0.0
        } else {
            f64::INFINITY
        };
        if r > worst.0 {
            worst = (r, i);
        }
    }
    worst
}

/// `path` with its `*` segment expanded over the keys of that object in `v`.
fn expand_pointer(v: &Value, path: &str) -> Vec<String> {
    match path.split_once("/*/") {
        None => vec![path.to_string()],
        Some((head, tail)) => v
            .pointer(head)
            .and_then(Value::as_object)
            .map(|o| o.keys().map(|k| format!("{head}/{k}/{tail}")).collect())
            .unwrap_or_default(),
    }
}

/// Takes the series of `ps` out of both results and returns the largest
/// |tabular_i − heos_i| / max_j |heos_j| over them, with its path.
fn take_peak_scaled(id: &str, ps: PeakScaled, heos: &mut Value, tab: &mut Value) -> (f64, String) {
    let mut worst = (0.0_f64, String::new());
    let paths: Vec<String> = ps
        .paths
        .iter()
        .flat_map(|p| expand_pointer(heos, p))
        .collect();
    assert!(!paths.is_empty(), "{id}: no peak-scaled series");
    for path in &paths {
        let h = heos.pointer_mut(path).map(Value::take);
        let t = tab.pointer_mut(path).map(Value::take);
        let (Some(Value::Array(h)), Some(Value::Array(t))) = (h, t) else {
            panic!("{id}: series {path} missing or not an array");
        };
        assert_eq!(h.len(), t.len(), "{id}: series {path} length");
        let peak = h
            .iter()
            .filter_map(Value::as_f64)
            .fold(0.0_f64, |a, x| a.max(x.abs()));
        for (i, (hv, tv)) in h.iter().zip(&t).enumerate() {
            let (Some(a), Some(b)) = (hv.as_f64(), tv.as_f64()) else {
                assert_eq!(hv, tv, "{id}: {path}[{i}] non-numeric mismatch");
                continue;
            };
            let d = (a - b).abs() / peak;
            if d > worst.0 {
                worst = (d, format!("{path}[{i}]"));
            }
        }
    }
    worst
}

const fn tol(tol: f64) -> Expect {
    Expect {
        tol,
        prefix: None,
        noise: 0.0,
        peak_scaled: None,
        film_heat: None,
        dome_edge: &[],
    }
}

const fn prefix(tol: f64, n: usize) -> Expect {
    Expect {
        tol,
        prefix: Some(n),
        noise: 0.0,
        peak_scaled: None,
        film_heat: None,
        dome_edge: &[],
    }
}

const fn noise(tol: f64, noise: f64) -> Expect {
    Expect {
        tol,
        prefix: None,
        noise,
        peak_scaled: None,
        film_heat: None,
        dome_edge: &[],
    }
}

/// The fields of [`Expect::dome_edge`].
const DOME_EDGE_FIELDS: [&str; 10] = [
    "phase",
    "quality",
    "condensateFractions",
    "specificHeat",
    "cv",
    "speedOfSound",
    "thermalConductivity",
    "reynolds",
    "mach",
    "drawnQuality",
];

fn drop_dome_edge(v: &mut Value, paths: &[&str]) {
    for path in paths {
        if let Some(Value::Object(o)) = v.pointer_mut(path) {
            for f in DOME_EDGE_FIELDS {
                o.remove(f);
            }
        }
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
    drop_dome_edge(&mut heos, e.dome_edge);
    drop_dome_edge(&mut tab, e.dome_edge);
    if e.noise > 0.0 {
        zero_noise(&mut heos, e.noise);
        zero_noise(&mut tab, e.noise);
    }
    let peak_scaled = e.peak_scaled.map(|ps| {
        let (worst, at) = take_peak_scaled(id, ps, &mut heos, &mut tab);
        println!("  peak-scaled series: max |Δ|/peak = {worst:.2e} at {at}");
        (ps, worst, at)
    });
    let film_heat = e.film_heat.map(|fh| {
        let (worst, i) = take_film_heat(id, fh, e.tol, &mut heos, &mut tab);
        println!(
            "  film-heat series: max |Δ|/bar = {worst:.2e} at {}/{}[{i}]",
            fh.tank, fh.heat
        );
        (worst, i)
    });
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
    if let Some((worst, i)) = film_heat {
        assert!(
            worst <= 1.0,
            "{id}: film heat {worst:e} of its bar at [{i}]"
        );
    }
    if let Some((ps, worst, at)) = peak_scaled {
        assert!(
            worst <= ps.tol,
            "{id}: peak-scaled difference {worst:e} at {at} > {:e}",
            ps.tol
        );
    }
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
    "examples/n2o-self-pressurizing-feed-two-zone-tank",
    "examples/n2o-helium-pressurized-feed-two-zone-tank",
    "examples/lh2-tank-no-vent-fill-two-zone-tank",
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
// Measured 3.9e-8 (.conductors.ax6.heatFlux); 0 → 0 iterations.
case!(
    spacecraft_radiator,
    "examples",
    "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    tol(1e-7)
);
// Each convection conductor's heat changes sign when the cold front passes
// its segment (conv17 at t = 11 s: −0.0188 W against a 2.07e4 W peak), so a
// relative bar there measures the tables' property error against a value
// that is not resolvable: at that sample the backends agree to 4.6e-7 W
// (2.2e-5 relative, 2.2e-11 of the peak), the same with the 0.5.2 solver at
// tolerance 1e-12.  The conductors' heat rate and flux are therefore held to
// an absolute difference scaled to their HEOS peak (`PeakScaled`,
// dimensionless), measured 2.7e-8 (`/conductors/conv3/heatFlux[21]`);
// every other field keeps the relative rule, measured 2.0e-7
// (`.nodes.n3.thermalConductivity[21]`); Newton 7585 → 7585.
case!(
    cryogenic_line_cooldown,
    "examples",
    "cryogenic-line-cooldown",
    Expect {
        peak_scaled: Some(PeakScaled {
            paths: &["/conductors/*/heatRate", "/conductors/*/heatFlux"],
            tol: 1e-7,
        }),
        ..tol(5e-6)
    },
    slow
);
// Measured 5.7e-7 (.branches.vent.dynamicPressure[15]); Newton 956 → 953.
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
// Measured 3.2e-9 (.branches.feedLine.dP[1]); Newton 441 → 441.
// HEOS answers 91 % of the backend updates (`unsupportedInput`): the Dyer
// injector's homogeneous-equilibrium term is a (P, s) flash, which the
// tables do not serve, so most of this solve is HEOS in both runs.  The
// feed line draws saturated liquid, so at sample 1 the manifold is
// subcooled liquid at 47.6 bar, a table-served state; its interpolation
// error, within the tables' 1e-7 bound, sets the maximum.  Without the
// draw the manifold stays two-phase and the maximum is 2.7e-11.
case!(
    n2o_self_pressurizing_feed,
    "examples",
    "n2o-self-pressurizing-feed",
    tol(1e-8)
);
// Measured 5.9e-7 (.branches.injector.dP[140]), the tank rates 1.8e-9 of
// their peak; Newton 1581 → 1580.  Both zones sit on their saturation
// lines while the tank drains (separation and rain-out hold them there), so
// their phase labels and the line-switched properties flip between the
// backends with the last bit of h; they are dropped (`dome_edge`).  The
// separation, rain-out, ingestion and evaporation rates pass through zero
// and are held to their peak.
case!(
    n2o_self_pressurizing_feed_two_zone_tank,
    "examples",
    "n2o-self-pressurizing-feed-two-zone-tank",
    Expect {
        dome_edge: &["/nodes/runLiquid", "/nodes/runUllage", "/branches/feedLine"],
        peak_scaled: Some(PeakScaled {
            paths: &[
                "/tanks/*/separationRate",
                "/tanks/*/rainOutRate",
                "/tanks/*/gasIngestionRate",
                "/tanks/*/evaporationRate",
            ],
            tol: 4e-9,
        }),
        ..tol(1.2e-6)
    }
);
// Measured 2.4e-8 (.branches.feedLine.dynamicPressure[2]); the vapor-side
// heat 1.5e-7 of its peak (/tanks/runTank/qVaporSide[3]); the liquid-side
// heat 0.57 of its bar (qLiquidSide[1]); Newton 1409 → 1410.  Both surfaces
// take the natural-convection law.  Its liquid side ties the surface to the
// liquid at about 500 W/(m²·K), so the tabular liquid temperature's offset of
// 3.4e-7 K (TL[1]) moves T_s by 4.9e-7 K, and the early surface heats carry
// it at 5.8e-7 (qVaporSide[1]) and 4.3e-7 (qLiquidSide[1]) relative.  The
// vapor-side heat changes sign at 0.07 s and is held to its peak, as
// conductor heat that changes sign is.  The liquid-side heat is
// q = hA·(T_L − T_s), so a temperature error δT of the tables moves it by
// hA·δT to first order; it is held per sample to hA_i·δT_i + 2e-7·|q_i| with
// δT_i = 5.0e-9·T_L,i, the largest relative temperature error of the
// NitrousOxide tables against HEOS (docs/dev/tabular-backend.md, accuracy
// table).  At 288 K that is 1.4e-6 K, above the 3.4e-7 K offset measured
// here.  The ullage
// mixture is helium over N₂O vapor that rain-out holds on its saturation
// line, and the liquid sits on its saturated-liquid line once it flashes, so
// both zones are dome edges as in the two-zone tank of one fluid; for the
// mixture the edge fields include its N₂O condensate fraction, which is
// rounding-level fog (at most 6.4e-15 on HEOS, 3.4e-13 on tabular).  The helium is HEOS in both
// runs (mixture components always are).
case!(
    n2o_helium_pressurized_feed_two_zone_tank,
    "examples",
    "n2o-helium-pressurized-feed-two-zone-tank",
    Expect {
        dome_edge: &["/nodes/runLiquid", "/nodes/runUllage", "/branches/feedLine"],
        peak_scaled: Some(PeakScaled {
            paths: &[
                "/tanks/*/separationRate",
                "/tanks/*/rainOutRate",
                "/tanks/*/gasIngestionRate",
                "/tanks/*/evaporationRate",
                "/tanks/*/qVaporSide",
            ],
            tol: 2e-7,
        }),
        film_heat: Some(FilmHeat {
            tank: "/tanks/runTank",
            heat: "qLiquidSide",
            zone: "/nodes/runLiquid",
            t_rel: 5.0e-9,
        }),
        ..tol(2e-7)
    }
);
// Measured 1.55e-5 (.tanks.tank.wallCondensationRate[18], as the first
// films form), conductor heat 1.4e-7 of its peak
// (/conductors/ihxAxial2/heatRate[102]); Newton 362 → 362.  The IHX ties
// carry heat that changes sign, so their heat is held to its peak.  The
// separation and rain-out flows of this fill are linear-solve noise below
// 1e-27 kg/s in both runs, so numbers below 1e-20 count as zero.
case!(
    lh2_tank_no_vent_fill_two_zone_tank,
    "examples",
    "lh2-tank-no-vent-fill-two-zone-tank",
    Expect {
        peak_scaled: Some(PeakScaled {
            paths: &["/conductors/*/heatRate", "/conductors/*/heatFlux"],
            tol: 3e-7,
        }),
        ..noise(3e-5, 1e-20)
    }
);
// Measured 3.9e-7 (.branches.FT1LV.dP[4222]); Newton 22082 → 22053; HEOS
// answers 0.00 % of the backend updates.  The twelve 4.4 N thruster valves
// stay closed.  Their ṁ = 0 rows carry linear-solve rounding, below
// 3e-28 kg/s in the tabular run and up to 1.1e-24 kg/s in the HEOS run
// (B1 at 12.4 s, the step before the fuel regulator opens), which their
// 3.4e-8 m² flow area turns into a mass flux of 3.3e-17 kg/(m²·s) and a
// Reynolds number of 7.6e-18; the locked-up fuel regulator's row carries
// up to 6.2e-17 kg/s.  Numbers below 1e-16 count as zero.  The
// smallest physical flow of the run, the 5e-7 kg/s a blocking check valve
// passes through its R₀ regularization, has a mass flux of 1.6 kg/(m²·s).
case!(
    messenger_dual_mode_propulsion_mercury_orbit_insertion,
    "examples",
    "messenger-dual-mode-propulsion-mercury-orbit-insertion",
    noise(1e-6, 1e-16)
);

// ── builders ────────────────────────────────────────────────────────────
// Measured 1.1e-9 (.conductors.conv3.heatFlux[1]); Newton 5892 → 5892.
case!(
    chilldown2p_default,
    "builders",
    "chilldown2p-default",
    tol(5e-9)
);
// Measured 1.3e-8 (.conductors.conv4.heatFlux[1]); Newton 2198 → 2198.
case!(
    chilldown2p_n4,
    "builders",
    "chilldown2p-n4-l60.96-p0.5169e6-dt15-end300",
    tol(2e-6)
);
// Measured 4.5e-8 (.nodes.f2.thermalConductivity[5]); Newton 2367 → 2367.
case!(
    chilldown2p_n3,
    "builders",
    "chilldown2p-n3-l60.96-p0.4257e6-dt10-end300",
    tol(2e-7)
);
// Compared through sample 4, the last step before the steps without a
// reachable fixed point (from t = 40→50 s, `examples_golden.rs`), which
// report non-converged in both runs: measured 7.3e-10
// (`.nodes.f1.specificHeat[0]`).  Whole trajectory 1.3e-6
// (`.conductors.cond2.heatFlux[20]`); Newton 27259 → 27304 (+0.2 %).
case!(
    chilldown2p_subcooled,
    "builders",
    "chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200",
    prefix(5e-7, 5)
);
// Measured 4.3e-8 (.conductors.cond2.heatRate[16]); Newton 2755 → 2755.
case!(
    chilldown2p_lh2_dh,
    "builders",
    "chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150",
    tol(1e-7)
);
// Measured 3.0e-9 (.conductors.cond1.heatRate[2]); Newton 364 → 364.
case!(
    chilldown2p_ttwf,
    "builders",
    "chilldown2p-n2-l6-ttwf-dt2.5-end5",
    tol(1e-8)
);
// Measured 1.6e-9 (.conductors.cond1.heatFlux[2]); Newton 193 → 193.
case!(
    chilldown2p_ttwf_front,
    "builders",
    "chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5",
    tol(2e-9)
);
// Measured 6.9e-7 (`.nodes.f2.thermalConductivity[7]`); Newton 2416 → 2416.
// The dome-edge steps from t = 35→40 s report non-converged in both runs
// (`examples_golden.rs`); both land on the same states.
case!(
    chilldown2p_nbs_sub61,
    "builders",
    "chilldown2p-nbs-subLN2-P61.74-flow-n3-end60",
    tol(2e-6)
);
// Compared through sample 6, the last step before the dome-edge steps that
// report non-converged in both runs (from t = 30→35 s, `examples_golden.rs`):
// measured 3.6e-9 (`.conductors.cond2.heatFlux[6]`).  From those steps the
// ≤ 1e-7 property difference selects different outer iterates: whole
// trajectory 9.8e-1 (`.conductors.conv1.heatTransferCoeff[16]`), Newton
// 4058 → 4060.
case!(
    chilldown2p_nbs_sub74,
    "builders",
    "chilldown2p-nbs-subLN2-P74.97-flow-n3-end100",
    prefix(1e-8, 7)
);
// Measured 6.5e-9 (.conductors.cond2.heatRate[7]); Newton 1518 → 1518.
case!(
    chilldown2p_nbs_sat86,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-flow-n3-end60",
    tol(2e-7)
);
// Measured 6.3e-9 (.conductors.conv3.heatFlux[1]); Newton 1879 → 1879.
case!(
    chilldown2p_nbs_sat86_noinertia,
    "builders",
    "chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60",
    tol(5e-8)
);
// Measured 1.1e-9 (.conductors.conv3.heatFlux[1]); Newton 5892 → 5892.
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
