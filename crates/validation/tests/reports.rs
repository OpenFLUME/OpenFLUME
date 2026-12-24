//! Regenerates every validation report from live solves and compares it with
//! the committed `docs/validation` copy: every number within its stated
//! tolerance (`reports::check`), every gate and sentence identical.  The slow
//! reports (minutes) are `#[ignore = "slow: …"]` and run in the weekly CI job.
//!
//! Each report is regenerated on the real-fluid backend its committed copy
//! states (`reports::committed_backend`), so the test checks the committed
//! evidence as generated; `openflume-report check --backend …` (CI) checks
//! the other backend.  The `heos_*` tests cross-check HEOS against the
//! committed default-backend reports (`check_report_against_default`), the
//! weekly HEOS evidence; they apply once the committed copy states the
//! default backend.

use std::path::PathBuf;

use openflume_validation::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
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

fn cross_check_heos(name: &str) {
    let dir = scratch(&format!("heos-{name}"));
    let committed =
        reports::committed_backend(name, &docs()).unwrap_or_else(|e| panic!("{name}: {e}"));
    if committed != DEFAULT_REAL_FLUID_BACKEND {
        // Committed HEOS evidence: `check` above already checks HEOS.
        return;
    }
    let cmp = reports::check_report_against_default(name, &docs(), &dir, PropertyBackend::Heos)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        cmp.passed(),
        "{name} (HEOS against the committed default-backend report): {}\nfirst text differences: {:?}\nfirst violations: {:?}\nensemble band failures: {:?}",
        cmp.summary(),
        cmp.text_diffs.iter().take(5).collect::<Vec<_>>(),
        cmp.violations().take(10).collect::<Vec<_>>(),
        cmp.band_failures().collect::<Vec<_>>()
    );
}

#[test]
fn heos_benchmarks() {
    cross_check_heos("benchmarks");
}
#[test]
fn heos_choked_flow() {
    cross_check_heos("choked-flow");
}
#[test]
fn heos_mixture_tank() {
    cross_check_heos("mixture-tank");
}

#[test]
fn heos_tank_pressurization() {
    cross_check_heos("tank-pressurization");
}
#[test]
fn heos_two_zone_tank() {
    cross_check_heos("two-zone-tank");
}
#[test]
#[ignore = "slow: ~5 min (the chilldown solves on HEOS)"]
fn heos_chilldown() {
    cross_check_heos("chilldown");
}
#[test]
#[ignore = "slow: minutes (the MRS panel chains on HEOS)"]
fn heos_mrs() {
    cross_check_heos("mrs");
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
report_test!(mixture_tank, "mixture-tank");
report_test!(tank_pressurization, "tank-pressurization");
report_test!(tank_transient, "tank-transient");
report_test!(thermal, "thermal");
report_test!(two_zone_tank, "two-zone-tank");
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
                    | "mixture-tank"
                    | "tank-pressurization"
                    | "tank-transient"
                    | "thermal"
                    | "two-zone-tank"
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
