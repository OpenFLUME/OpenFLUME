//! Regenerates every validation report from live solves and compares it with
//! the committed `docs/validation` copy: every number within its stated
//! tolerance (`reports::check`), every gate and sentence identical.  The slow
//! reports (minutes) are `#[ignore = "slow: …"]` and run in the weekly CI job.
//!
//! Each report is regenerated on the real-fluid backend its committed copy
//! states (`reports::committed_backend`), so the test checks the committed
//! evidence as generated; `openflume-report check --backend …` (CI) checks
//! the other backend.

use std::path::PathBuf;

use openflume_validation::reports::{self, check::Tolerances};

fn docs() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/validation")
}

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "openflume-reports-test-{}-{name}",
        std::process::id()
    ))
}

fn check(name: &str) {
    let dir = scratch(name);
    let backend =
        reports::committed_backend(name, &docs()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let cmp = reports::check_report(name, &docs(), &dir, &Tolerances::default(), backend)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        cmp.passed(),
        "{name}: {}\nfirst text differences: {:?}\nfirst violations: {:?}\nensemble band failures: {:?}",
        cmp.summary(),
        cmp.text_diffs.iter().take(5).collect::<Vec<_>>(),
        cmp.violations().take(10).collect::<Vec<_>>(),
        cmp.band_failures().collect::<Vec<_>>()
    );
}

macro_rules! report_test {
    ($fn:ident, $name:literal) => {
        #[test]
        fn $fn() {
            check($name);
        }
    };
    ($fn:ident, $name:literal, slow: $why:literal) => {
        #[test]
        #[ignore = $why]
        fn $fn() {
            check($name);
        }
    };
}

report_test!(benchmarks, "benchmarks");
report_test!(choked_flow, "choked-flow");
report_test!(compressible, "compressible");
report_test!(engine_balance, "engine-balance");
report_test!(fluid_transient, "fluid-transient");
report_test!(hydraulics, "hydraulics");
report_test!(microfluidics, "microfluidics");
report_test!(tank_pressurization, "tank-pressurization");
report_test!(tank_transient, "tank-transient");
report_test!(thermal, "thermal");
report_test!(combustion, "combustion", slow: "slow: ~50 s (reacting-junction twin Newton iteration, wall-stack and startup solves)");
report_test!(chilldown, "chilldown", slow: "slow: ~6 min (about 170 NBS 9264 chilldown solves on a thread pool)");
report_test!(mrs, "mrs", slow: "slow: minutes (eleven panel-chain solve sets)");

#[test]
fn every_registered_report_has_a_test_or_is_listed() {
    for r in reports::list() {
        assert!(
            matches!(
                r.name,
                "benchmarks"
                    | "choked-flow"
                    | "compressible"
                    | "engine-balance"
                    | "fluid-transient"
                    | "hydraulics"
                    | "microfluidics"
                    | "tank-pressurization"
                    | "tank-transient"
                    | "thermal"
                    | "combustion"
                    | "mrs"
                    | "chilldown"
            ),
            "report {} has no regeneration test",
            r.name
        );
    }
    assert!(
        reports::list()
            .iter()
            .all(|r| docs().join(r.output).exists())
    );
}
