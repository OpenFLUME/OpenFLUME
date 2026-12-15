//! Statistics of the checked-in subcooled-LN₂ perturbation study (docs/dev/porting-record.md,
//! "FINDING 1, follow-up"; raw results in
//! `tools/typescript-reference/overlay/scripts/rust-port/chill-sensitivity-results/`).
//!
//! Protocol of the study: the chilldown report's configuration of a Table-6
//! row (N = 3, Δt = 5 s, measured initial wall temperature T₀, K = 2 inlet,
//! outlet 101.325 kPa), every solid node started at T₀·(1 + ε), the station-4
//! knee (T_sat(P_local) + 15 K) evaluated; the same ε ladder is solved by the
//! TypeScript solver (v0.4.1, CoolProp) and by the Rust solver (heos).  The
//! samples are therefore *paired* by ε.
//!
//! Two questions, two tests, both on the knee time in seconds over the
//! perturbed solves with |ε| ≥ 1e-13 (57 pairs per row, 111 for 61.74 psia):
//!
//! 1. Is there a detectable difference between the TS and Rust ensembles?
//!    Two-sample Kolmogorov–Smirnov, α = 0.05.  "Not detected" is all it can
//!    say: at these n the test only rejects for D above 0.18–0.25.
//! 2. Are the two solvers *equivalent* in mean knee time?  Paired TOST
//!    (two one-sided t-tests, α = 0.05 each, i.e. the 90 % confidence interval
//!    of the mean TS − Rust difference must lie inside ±Δ).  Δ = 0.8 s is the
//!    TypeScript solver's own knee response to a 1e-15 relative perturbation
//!    at 61.74 psia (docs/dev/porting-record.md item 1: TS alone, |ε| ≤ 1e-14 moves the knee by
//!    up to 0.8 s), i.e. the smallest reproducibility band documented.
//!    Equivalence at that margin is NOT shown for any row; the test pins that
//!    result and the margins that would be needed, which the docs quote.
//!
//! The ensemble envelopes the chilldown report check uses for these rows
//! (`reports::chilldown_check`) are verified here against the same data.

use openflume_core::math::DetMath;
use std::path::PathBuf;

use openflume_validation::reports::chilldown_check::SUBCOOLED_LN2_N3_ENSEMBLE;
use serde_json::Value;

fn results_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../tools/typescript-reference/overlay/scripts/rust-port/chill-sensitivity-results",
    )
}

struct Solve {
    side: String,
    eps: f64,
    knee_s: f64,
}

fn load(row: &str) -> Vec<Solve> {
    let path = results_dir().join(format!("{row}-N3.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let v: Value = serde_json::from_str(&text).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| Solve {
            side: r["side"].as_str().unwrap().to_string(),
            eps: r["eps"].as_f64().unwrap(),
            knee_s: r["kneeS"]
                .as_f64()
                .unwrap_or_else(|| panic!("{row}: a solve without a knee")),
        })
        .collect()
}

/// (TS knee, Rust knee) at equal ε, |ε| ≥ 1e-13, sorted by ε.
fn pairs(row: &str) -> Vec<(f64, f64)> {
    let all = load(row);
    let side = |s: &str| -> Vec<&Solve> { all.iter().filter(|x| x.side == s).collect() };
    let (ts, rust) = (side("ts"), side("rust"));
    let mut out: Vec<(f64, f64, f64)> = ts
        .iter()
        .filter(|t| t.eps.abs() >= 1e-13)
        .map(|t| {
            let r = rust
                .iter()
                .find(|r| r.eps == t.eps)
                .unwrap_or_else(|| panic!("{row}: no Rust solve at eps {}", t.eps));
            (t.eps, t.knee_s, r.knee_s)
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, t, r)| (t, r)).collect()
}

/// Two-sample KS statistic D = sup |F₁ − F₂| (ties stepped together).
fn ks_statistic(a: &[f64], b: &[f64]) -> f64 {
    let mut a = a.to_vec();
    let mut b = b.to_vec();
    a.sort_by(f64::total_cmp);
    b.sort_by(f64::total_cmp);
    let (n, m) = (a.len() as f64, b.len() as f64);
    let (mut i, mut j, mut d) = (0, 0, 0.0f64);
    while i < a.len() && j < b.len() {
        let x = a[i].min(b[j]);
        while i < a.len() && a[i] <= x {
            i += 1;
        }
        while j < b.len() && b[j] <= x {
            j += 1;
        }
        d = d.max((i as f64 / n - j as f64 / m).abs());
    }
    d
}

/// Asymptotic KS p-value with Stephens' small-sample correction
/// (Numerical Recipes §14.3): Q_KS((√nₑ + 0.12 + 0.11/√nₑ)·D).
fn ks_p_value(d: f64, n: usize, m: usize) -> f64 {
    let ne = (n * m) as f64 / (n + m) as f64;
    let lambda = (ne.sqrt() + 0.12 + 0.11 / ne.sqrt()) * d;
    let mut sum = 0.0;
    for j in 1..=100 {
        let term = (-2.0 * (j * j) as f64 * lambda * lambda).dexp();
        sum += if j % 2 == 1 { term } else { -term };
        if term < 1e-12 {
            break;
        }
    }
    (2.0 * sum).clamp(0.0, 1.0)
}

/// 5 % critical value of the two-sample KS statistic (asymptotic):
/// c(α)·√((n+m)/(nm)), c(0.05) = √(−ln(0.025)/2) = 1.3581.
fn ks_critical(n: usize, m: usize) -> f64 {
    1.358_101_515_740_619_5 * (((n + m) as f64) / ((n * m) as f64)).sqrt()
}

/// One-sided 95 % Student-t quantile t(0.95; df) for the sample sizes of the
/// study (scipy.stats.t.ppf(0.95, df)); TOST at α = 0.05 uses the 90 % CI.
fn t95(df: usize) -> f64 {
    match df {
        56 => 1.672_522_303_075_577,
        110 => 1.658_824_187_414_091,
        _ => panic!("no hard-coded t quantile for df = {df}"),
    }
}

struct Tost {
    n: usize,
    mean: f64,
    lo: f64,
    hi: f64,
}

/// 90 % CI of the mean paired difference TS − Rust [s].
fn paired_ci90(p: &[(f64, f64)]) -> Tost {
    let d: Vec<f64> = p.iter().map(|(t, r)| t - r).collect();
    let n = d.len();
    let mean = d.iter().sum::<f64>() / n as f64;
    let var = d.iter().map(|x| (x - mean).dpowi(2)).sum::<f64>() / (n - 1) as f64;
    let half = t95(n - 1) * (var / n as f64).sqrt();
    Tost {
        n,
        mean,
        lo: mean - half,
        hi: mean + half,
    }
}

/// Equivalence margin [s]: the TS-alone knee response to |ε| ≤ 1e-14 at
/// 61.74 psia (docs/dev/porting-record.md, FINDING 1 follow-up, item 1).
const TOST_MARGIN_S: f64 = 0.8;

/// Row, D, smallest margin at which TOST would conclude equivalence
/// (max(|lo|, |hi|) of the 90 % CI) [s] — the values the docs quote.
const ROWS: [(&str, f64, f64); 5] = [
    ("subLN2-P36.75", 0.088, 1.46),
    ("subLN2-P49.97", 0.105, 2.45),
    ("subLN2-P61.74", 0.063, 1.58),
    ("subLN2-P74.97", 0.088, 3.70),
    ("subLN2-P86.73", 0.088, 3.49),
];

#[test]
fn ks_detects_no_difference_between_the_ts_and_rust_ensembles() {
    for (row, d_doc, _) in ROWS {
        let p = pairs(row);
        let ts: Vec<f64> = p.iter().map(|x| x.0).collect();
        let rust: Vec<f64> = p.iter().map(|x| x.1).collect();
        let (n, m) = (ts.len(), rust.len());
        let d = ks_statistic(&ts, &rust);
        let crit = ks_critical(n, m);
        let pv = ks_p_value(d, n, m);
        println!("{row}: KS D = {d:.4} (n = {n} + {m}), 5 % critical {crit:.3}, p = {pv:.3}");
        assert!(n == 57 || n == 111, "{row}: n = {n}");
        assert_eq!(n, m);
        // The documented D (3 digits).
        assert!((d - d_doc).abs() < 5e-4, "{row}: D = {d}");
        assert!(d < crit, "{row}: D = {d} ≥ {crit}");
        // Docs: "p ≥ 0.89" (asymptotic with Stephens' correction).
        assert!(pv >= 0.89, "{row}: p = {pv}");
    }
}

#[test]
fn paired_tost_does_not_show_equivalence_at_the_1e_15_noise_margin() {
    for (row, _, margin_doc) in ROWS {
        let t = paired_ci90(&pairs(row));
        let needed = t.lo.abs().max(t.hi.abs());
        let equivalent = -TOST_MARGIN_S < t.lo && t.hi < TOST_MARGIN_S;
        println!(
            "{row}: n = {}, mean TS − Rust = {:+.3} s, 90 % CI [{:+.3}, {:+.3}] s, \
             equivalent within ±{TOST_MARGIN_S} s: {equivalent}; margin needed {needed:.2} s",
            t.n, t.mean, t.lo, t.hi
        );
        // The documented result: equivalence is not shown at ±0.8 s ...
        assert!(!equivalent, "{row}: equivalence now shown; update the docs");
        // ... and the margin it would take (to 0.01 s).
        assert!((needed - margin_doc).abs() < 0.01, "{row}: {needed}");
    }
}

#[test]
fn report_check_envelopes_are_the_ensemble_min_and_max() {
    for band in SUBCOOLED_LN2_N3_ENSEMBLE {
        let all = load(band.row);
        let lo = all.iter().map(|s| s.knee_s).fold(f64::INFINITY, f64::min);
        let hi = all
            .iter()
            .map(|s| s.knee_s)
            .fold(f64::NEG_INFINITY, f64::max);
        // Constants are the envelope rounded outward to 0.01 s.
        assert!(
            band.min_s <= lo && lo - band.min_s < 0.01,
            "{}: min {lo}",
            band.row
        );
        assert!(
            band.max_s >= hi && band.max_s - hi < 0.01,
            "{}: max {hi}",
            band.row
        );
        assert_eq!(all.len(), band.solves, "{}", band.row);
    }
}

#[test]
fn subcooled_74_97_ensemble_median_is_inside_the_slow_gate_band() {
    // The data behind `chilldown_baseline`'s ensemble-aware 74.97 psia gate:
    // single draws exceed 1.6 × 100 s in 12 of 71 TS and 9 of 71 Rust solves
    // (ε = 0 included), the medians do not.
    let all = load("subLN2-P74.97");
    for (side, over_doc) in [("ts", 12), ("rust", 9)] {
        let mut k: Vec<f64> = all
            .iter()
            .filter(|s| s.side == side)
            .map(|s| s.knee_s)
            .collect();
        k.sort_by(f64::total_cmp);
        let median = k[k.len() / 2];
        let over = k.iter().filter(|&&x| x >= 160.0).count();
        println!(
            "{side}: n = {}, median {median:.2} s, {over} ≥ 160 s",
            k.len()
        );
        assert_eq!(k.len(), 71);
        assert_eq!(over, over_doc);
        assert!(median < 160.0 && median > 50.0);
    }
}
