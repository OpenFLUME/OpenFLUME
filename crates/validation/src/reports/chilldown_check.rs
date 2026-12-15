//! `--check` policy of the chilldown report.
//!
//! The subcooled-LN₂ rows of NBS 9264 Table 6 are numerically chaotic: the
//! station-4 knee of these solves is a draw from a multimodal distribution
//! whose spread (standard deviation 6–19 s at N = 3) is reached by a relative
//! perturbation of 1e-13 of the initial wall temperature, and the TypeScript
//! solver shows the same spread on its own (docs/dev/porting-record.md, FINDING 1; report
//! section "Numerical reproducibility of the subcooled-LN₂ rows").  The last
//! ulp of a libm function differs between platforms, so the digits of these
//! rows, and of every statistic and sentence that includes them, are not
//! reproducible across platforms, and a digit-by-digit comparison with the
//! committed (macOS-generated) report would fail for no physical reason.
//!
//! The check therefore
//!
//! * removes the *chaotic units* (table rows, paragraphs, list items that
//!   quote a subcooled-LN₂ solve, see [`is_chaotic`]) from the digit-by-digit
//!   comparison, together with the representative-subset row of subcooled
//!   LH₂ 86.73 psia, whose N = 6 knee is branch-sensitive as well, and with
//!   two more branch-sensitive subcooled-LH₂ units (the 300 K start of
//!   111.72 psia and the Fig. 5 trace run, found when the tabular backend
//!   landed them on another branch than HEOS); every other
//!   unit, including every saturated-LN₂ and LH₂ row, the other subcooled-LH₂
//!   rows and the statistics that exclude subcooled LN₂, is still compared exactly
//!   (`check::Tolerances`), and
//! * checks the N = 3 Table-6 knee of each subcooled-LN₂ row, in the committed
//!   and in the regenerated report, against the envelope (min … max) of the
//!   checked-in perturbation ensemble of that row (TypeScript and Rust solves,
//!   [`SUBCOOLED_LN2_N3_ENSEMBLE`]), widened by [`ENVELOPE_MARGIN_S`].
//!
//! Not band-checked (no ensemble exists for them): the N = 6/12/30, Δt-halved,
//! K = 1/5, 12.05 psia outlet, 300 K start, legacy-layout and trace-run
//! variants of the subcooled-LN₂ rows.  They are regenerated and must not
//! fail to solve (a failed solve is a non-chaotic list item), but their
//! digits are not compared.

use super::check::{self, BandCheck, Comparison, Tolerances};

/// Envelope of the perturbation study of one subcooled-LN₂ row: report
/// configuration (N = 3, Δt = 5 s, measured T₀, K = 2, outlet 101.325 kPa),
/// solid initial temperature T₀·(1 + ε) for ε = 0, ±1e-15 … ±1e-4; station-4
/// knee (s), min and max over the TS and Rust solves, rounded outward to
/// 0.01 s (verified against the data by `tests/chill_sensitivity_ensemble.rs`).
#[derive(Clone, Copy, Debug)]
pub struct EnsembleBand {
    /// Row id, also the file stem of the raw results.
    pub row: &'static str,
    /// Prefix of the row's line in Table 6 of the report.
    pub table6_prefix: &'static str,
    /// Number of solves in the ensemble (TS + Rust).
    pub solves: usize,
    pub min_s: f64,
    pub max_s: f64,
}

pub const SUBCOOLED_LN2_N3_ENSEMBLE: [EnsembleBand; 5] = [
    EnsembleBand {
        row: "subLN2-P36.75",
        table6_prefix: "| LN₂ | subcooled | 36.75 |",
        solves: 142,
        min_s: 265.78,
        max_s: 376.00,
    },
    EnsembleBand {
        row: "subLN2-P49.97",
        table6_prefix: "| LN₂ | subcooled | 49.97 |",
        solves: 142,
        min_s: 214.64,
        max_s: 259.85,
    },
    EnsembleBand {
        row: "subLN2-P61.74",
        table6_prefix: "| LN₂ | subcooled | 61.74 |",
        solves: 274,
        min_s: 144.59,
        max_s: 215.69,
    },
    EnsembleBand {
        row: "subLN2-P74.97",
        table6_prefix: "| LN₂ | subcooled | 74.97 |",
        solves: 142,
        min_s: 144.85,
        max_s: 187.94,
    },
    EnsembleBand {
        row: "subLN2-P86.73",
        table6_prefix: "| LN₂ | subcooled | 86.73 |",
        solves: 142,
        min_s: 117.61,
        max_s: 177.32,
    },
];

/// Widening of each envelope (s): the ±0.8 s knee response of the TypeScript
/// solver to a 1e-15 relative perturbation (the noise plateau below which no
/// branch change occurs), rounded up, plus the 0.05 s rounding of the
/// printed value.  An envelope of 142 draws can be exceeded by a new draw;
/// a value outside it by more than this is a finding to investigate, not a
/// tolerance to widen.
pub const ENVELOPE_MARGIN_S: f64 = 1.0;

/// Column of the "OpenFLUME N = 3 [s]" cell in a Table-6 row split at `|`.
const TABLE6_N3_CELL: usize = 6;

/// Table rows (prefix match) whose cells come from a subcooled-LN₂ solve or
/// aggregate over one.
const CHAOTIC_ROW_PREFIXES: &[&str] = &[
    "| LN₂ | subcooled |",
    "| LN₂ subcooled",
    "| subLN2-",
    "| All 18 rows |",
    "| 18 rows without a flagged step |",
    "| 14 trusted rows |",
    "| Subcooled LN₂ |",
    "| OpenFLUME, N = ",
    "| Rows with stalled steps",
    // Representative-subset row of subcooled LH₂ 86.73 psia: its N = 6 knee
    // is branch-sensitive (10⁻¹⁵ perturbations give 50.5–53.7 s;
    // docs/validation/chilldown-port-changes.md).  Its N = 3 value is still
    // compared exactly in Table 6.
    "| LH₂ subcooled | 86.73 | 62 | 60 (−3.2 %) |",
    // Initial-wall-temperature table, subcooled LH₂ 111.72 psia: its 300 K
    // start (N = 3) is branch-sensitive.  27 perturbations of the initial
    // wall temperature (ε = 0, ±1e-15 … ±1e-4) per backend give station-4
    // knees on the branches 38.8, 40.0, 40.4, 41.2 and 42.0 s; HEOS reaches
    // the tabular backend's 41.17 s at ε = −1e-10 and tabular HEOS's 40.42 s
    // at ε = +1e-10 (`chill-sensitivity-results/subLH2-P111.72-N3-T300.json`,
    // docs/validation/tabular-backend-impact.md).  Its measured-T₀ value is
    // still compared exactly in Table 6.
    "| LH₂ subcooled | 111.72 | 296.3 |",
    // Trace run Fig. 5 (subcooled LH₂ 86.73 psia, N = 6, Δt = 1.25 s, its own
    // measured T₀): the same branch sensitivity.  Station-4
    // knees 50.5–52.4 s (HEOS) and 50.5–52.1 s (tabular) under 27
    // perturbations each, ±3e-15 already switching branch
    // (`chill-sensitivity-results/nbs9264-fig05-N6.json`); every station
    // moves with the branch, so the pooled row and all four station rows.
    "| Fig. 5 | subcooled LH2",
    "| Fig. 5 | 1 |",
    "| Fig. 5 | 2 |",
    "| Fig. 5 | 3 |",
    "| Fig. 5 | 4 |",
    // Outlet-pressure table of the subcooled 61.74 psia case.
    "| 3 | 101.325 |",
    "| 3 | 83.08 ",
    "| 30 | 101.325 |",
    "| 30 | 83.08 ",
    // Trace runs of the subcooled-LN₂ tests (Figs. 13, 14 of NBS 9264).
    "| Fig. 13 | 61.74 |",
    "| Fig. 14 | 86.73 |",
    "| Fig. 13 | subcooled LN2",
    "| Fig. 14 | subcooled LN2",
    "| Fig. 13 | 1 |",
    "| Fig. 13 | 2 |",
    "| Fig. 13 | 3 |",
    "| Fig. 13 | 4 |",
    "| Fig. 14 | 1 |",
    "| Fig. 14 | 2 |",
    "| Fig. 14 | 3 |",
    "| Fig. 14 | 4 |",
];

/// Template phrases (not generated text) of the paragraphs and list items
/// that quote a subcooled-LN₂ solve or a statistic over one.
const CHAOTIC_PHRASES: &[&str] = &[
    // Abstract and conclusions (18-row and 4-row subset statistics).
    "This report compares OpenFLUME's two-phase chilldown model",
    "Over all eighteen NBS 9264 Table-6 chilldown times",
    // Table 6 notes: ordering at matched pressure, flagged rows.
    "Chilldown time falls with driving pressure",
    // Time-step study.
    "Between Δt and Δt/2 the",
    "Not completed or not converged",
    "- LN₂ subcooled",
    // Inertia, inlet restriction, outlet pressure.
    "without the inertia",
    "Between K = 1 and K = 5",
    "The subcooled LN₂ inlet (",
    // Knee margin, initial temperature, layout.
    "Raising the margin from 15 K to 30 K",
    "With the 300 K start the mean absolute error",
    "The bracket spans",
    "With the legacy layout the N = 3 mean absolute error",
    // Subcooled liquid nitrogen diagnostics.
    "has the largest error of the",
    "**Shelf and handoff.**",
    "**Refinement.**",
    // Trace observations (ranges over all trusted runs, Figs. 13, 14 included).
    "for the subcooled ones",
    "- **Station 1",
    "- **Station 4",
    "- **150 K arrivals",
    "- **Front width",
    // Failed / stalled solve list.
    "### Solves that failed or did not converge",
    "|subLN2-",
];

/// Does a unit of the report quote a subcooled-LN₂ solve?
pub fn is_chaotic(unit: &str) -> bool {
    CHAOTIC_ROW_PREFIXES.iter().any(|p| unit.starts_with(p))
        || CHAOTIC_PHRASES.iter().any(|p| unit.contains(p))
}

fn table6_n3(report: &str, prefix: &str) -> Option<f64> {
    let line = report.lines().find(|l| l.starts_with(prefix))?;
    let cell = line.split('|').nth(TABLE6_N3_CELL)?;
    cell.split_whitespace().next()?.parse().ok()
}

/// Compare a regenerated chilldown report with the committed one.
pub fn compare(old: &str, new: &str, tol: &Tolerances) -> Comparison {
    let mut cmp = check::compare_markdown_excluding(old, new, tol, &is_chaotic);
    for b in SUBCOOLED_LN2_N3_ENSEMBLE {
        cmp.band_checks.push(BandCheck {
            label: format!("{} N = 3 knee [s]", b.row),
            old: table6_n3(old, b.table6_prefix),
            new: table6_n3(new, b.table6_prefix),
            lo: b.min_s - ENVELOPE_MARGIN_S,
            hi: b.max_s + ENVELOPE_MARGIN_S,
        });
    }
    cmp
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: &str = "| LN₂ | subcooled | 61.74 | 129 | 140 (+8.5 %) | 192.4 (+49.1 %) | 0 | +7.5 % | 212.1 (+64.4 %)* | 291 | Fig. 13 | trusted |";

    #[test]
    fn table6_value_is_read_from_the_n3_column() {
        assert_eq!(table6_n3(ROW, "| LN₂ | subcooled | 61.74 |"), Some(192.4));
    }

    #[test]
    fn chaotic_rows_are_band_checked_and_the_rest_exactly() {
        let sat = "| LN₂ | saturated | 86.73 | 130 | 140 (+7.7 %) | 122.1 (−6.1 %) |";
        let old = format!("{sat}\n{ROW}\n");
        // Another draw of the chaotic row, inside the ensemble: passes.
        let moved = ROW.replace("192.4 (+49.1 %)", "184.7 (+43.2 %)");
        let c = compare(&old, &format!("{sat}\n{moved}\n"), &Tolerances::default());
        assert_eq!(c.chaotic_units_skipped, 1);
        let b = &c.band_checks[2];
        assert!(b.passed(), "{b:?}");
        // Outside the envelope + margin: fails.
        let out = ROW.replace("192.4 (+49.1 %)", "230.0 (+78.3 %)");
        let c = compare(&old, &format!("{sat}\n{out}\n"), &Tolerances::default());
        assert!(!c.band_checks[2].passed());
        assert!(!c.passed());
        // A saturated row is still compared digit by digit.
        let sat2 = sat.replace("122.1 (−6.1 %)", "123.0 (−5.4 %)");
        let c = compare(&old, &format!("{sat2}\n{ROW}\n"), &Tolerances::default());
        assert_eq!(c.violations().count(), 2);
    }

    #[test]
    fn the_branch_sensitive_subcooled_lh2_units_are_chaotic() {
        for unit in [
            "| LH₂ subcooled | 111.72 | 296.3 | 40.4 (−1.4 %) | 40.0 (−2.5 %) | −0.4 s |",
            "| Fig. 5 | subcooled LH2, 5.9 atm | ParaHydrogen, N = 6, Δt = 1.25 s, T₀ = 296.5 K | yes | 63.1 | 38.2 |",
            "| Fig. 5 | 4 | 35.4 | 56.7 | 46.3 | 58.8 | 52.1 | −6.7 s | 150.7 |",
        ] {
            assert!(is_chaotic(unit), "{unit}");
        }
        // The robust rows of the same cases are still compared.
        for unit in [
            "| LH₂ | subcooled | 111.72 | 41 | 45 (+9.8 %) | 40.0 (−2.5 %) | 0 | +8.6 % | — | 296 | Fig. 6 | diagnostic |",
            "| Fig. 5 | LH2 | subcooled | 5.9 | subLH2-P86.73 | 597 | 4/4 | curveCrossingRegion | trusted |",
            "| Fig. 5 | 86.73 | 62 | 35.4 | 58.8 (−5.2 %) | 51.1 (−17.6 %) | 58.8 (−5.2 %) |",
        ] {
            assert!(!is_chaotic(unit), "{unit}");
        }
    }

    #[test]
    fn a_chaotic_paragraph_is_skipped_whole_and_an_emptied_list_is_tolerated() {
        let old = "Intro.\n\nNot completed or not converged:\n\n- LN₂ subcooled 61.74 psia, N = 30: 2 stalled step(s)\n\nRaising the margin from 15 K to 30 K moves\nthe time by +0.4 s to +54.4 s.\n\nEnd 1.0.\n";
        let new = "Intro.\n\nRaising the margin from 15 K to 30 K moves\nthe time by +0.4 s to +61.0 s.\n\nEnd 1.0.\n";
        let c = check::compare_markdown_excluding(old, new, &Tolerances::default(), &is_chaotic);
        assert!(c.passed(), "{c:?}");
        assert_eq!(c.chaotic_units_skipped, 1);
    }
}
