//! `openflume-report` — regenerate the validation reports from live Rust
//! solves (library: `openflume_validation::reports`).
//!
//! ```text
//! openflume-report list
//! openflume-report run [--out DIR] [--quick] [--backend heos|tabular] [NAME…]   # default: all (--quick skips the slow reports)
//! openflume-report check [--tol REL] [--docs DIR] [--quick] [--backend heos|tabular] [--against-default] [NAME…]
//! ```
//!
//! `check` compares with committed reports of the same backend.  With
//! `--against-default` it regenerates on `--backend` (not the default) and
//! cross-checks against the committed default-backend reports: identical
//! text (gates, verdicts, flags), numbers within one printed digit or 1e-5
//! relative (`Tolerances::cross_backend`).
//!
//! `--backend` selects the real-fluid backend of the model under test
//! (default: the default backend, `DEFAULT_REAL_FLUID_BACKEND`); references
//! stay on HEOS either way (`openflume_validation::real_fluid`).

use std::path::PathBuf;
use std::process::ExitCode;

use openflume_validation::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
use openflume_validation::reports::{self, check::Tolerances};

fn usage() -> ExitCode {
    eprintln!(
        "usage: openflume-report list | run [--out DIR] [--quick] [--backend heos|tabular] [NAME…] | check [--docs DIR] [--tol REL] [--quick] [--backend heos|tabular] [--against-default] [NAME…]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return usage();
    }
    let cmd = args.remove(0);
    let mut out = PathBuf::from("docs/validation");
    let mut docs = PathBuf::from("docs/validation");
    let mut tol = Tolerances::default();
    let mut quick = false;
    let mut backend = DEFAULT_REAL_FLUID_BACKEND;
    let mut against_default = false;
    let mut names: Vec<String> = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = PathBuf::from(it.next().unwrap_or_default()),
            "--docs" => docs = PathBuf::from(it.next().unwrap_or_default()),
            "--tol" => match it.next().and_then(|v| v.parse().ok()) {
                Some(v) => tol.rel = v,
                None => return usage(),
            },
            "--quick" => quick = true,
            "--against-default" => against_default = true,
            "--backend" => match it.next().as_deref().and_then(PropertyBackend::parse) {
                Some(b) => backend = b,
                None => return usage(),
            },
            s if s.starts_with("--") => return usage(),
            s => names.push(s.to_string()),
        }
    }
    if names.is_empty() {
        names = reports::list()
            .iter()
            .filter(|r| !(quick && r.slow))
            .map(|r| r.name.to_string())
            .collect();
    }
    match cmd.as_str() {
        "list" => {
            for r in reports::list() {
                println!(
                    "{:<20} {:<40} {}",
                    r.name,
                    r.output,
                    if r.slow { "slow" } else { "" }
                );
            }
            ExitCode::SUCCESS
        }
        "run" => {
            let mut opts = reports::Options::new(&out);
            opts.backend = backend;
            println!("real-fluid backend: {}", backend.as_str());
            let mut failed = false;
            for n in &names {
                match reports::run(n, &opts) {
                    Ok(s) => println!(
                        "== {} done in {:.1} s ({} files)",
                        s.name,
                        s.seconds,
                        s.files.len()
                    ),
                    Err(e) => {
                        eprintln!("== {n} FAILED: {e}");
                        failed = true;
                    }
                }
            }
            if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        "check" => {
            let scratch =
                std::env::temp_dir().join(format!("openflume-report-check-{}", std::process::id()));
            let mut failed = false;
            if against_default {
                println!(
                    "real-fluid backend: {} against the committed {} reports (cross-backend tolerances)",
                    backend.as_str(),
                    DEFAULT_REAL_FLUID_BACKEND.as_str()
                );
            } else {
                println!("real-fluid backend: {}", backend.as_str());
            }
            for n in &names {
                let t0 = std::time::Instant::now();
                let checked = if against_default {
                    reports::check_report_against_default(n, &docs, &scratch, backend)
                } else {
                    reports::check_report(n, &docs, &scratch, &tol, backend)
                };
                match checked {
                    Ok(c) => {
                        println!(
                            "{} {n}: {} ({:.1} s)",
                            if c.passed() { "ok  " } else { "FAIL" },
                            c.summary(),
                            t0.elapsed().as_secs_f64()
                        );
                        for (l, a, b) in c.text_diffs.iter().take(10) {
                            println!("  line {l}:\n    - {a}\n    + {b}");
                        }
                        for d in c.violations().take(20) {
                            println!(
                                "  line {}: {} → {} (rel {:.2e})",
                                d.line, d.old, d.new, d.rel
                            );
                        }
                        for b in c.band_failures() {
                            println!(
                                "  ensemble band {}: committed {:?}, regenerated {:?}, allowed [{:.2}, {:.2}]",
                                b.label, b.old, b.new, b.lo, b.hi
                            );
                        }
                        failed |= !c.passed();
                    }
                    Err(e) => {
                        println!("FAIL {n}: {e}");
                        failed = true;
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&scratch);
            if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        _ => usage(),
    }
}
