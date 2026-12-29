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
//!
//! The reports are independent: each solves its own models and writes its
//! own files, so `run` and `check` generate several at once, the slow ones
//! first, and print their results in the order of the names.  A report's
//! files do not depend on the thread it ran on.  `run` with one name prints
//! its progress; with several it prints one line per report.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::mpsc;

use openflume_validation::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
use openflume_validation::reports::{self, check::Tolerances};

fn usage() -> ExitCode {
    eprintln!(
        "usage: openflume-report list | run [--out DIR] [--quick] [--backend heos|tabular] [NAME…] | check [--docs DIR] [--tol REL] [--quick] [--backend heos|tabular] [--against-default] [NAME…]"
    );
    ExitCode::from(2)
}

/// `job(name)` for every name, on up to `available_parallelism` threads,
/// the reports marked slow first; `report(name, result)` sees the results
/// in the order of `names`, each as soon as it and those before it are done.
fn for_each_report<T: Send>(
    names: &[String],
    job: impl Fn(&str) -> T + Sync,
    mut report: impl FnMut(&str, T),
) {
    let slow = |n: &str| reports::info(n).is_some_and(|r| r.slow);
    let mut order: Vec<usize> = (0..names.len()).collect();
    // Stable: the slow reports, then the rest, each in the given order.
    order.sort_by_key(|&i| !slow(&names[i]));
    order.reverse();
    let queue = Mutex::new(order);
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, names.len().max(1));
    let (tx, rx) = mpsc::channel::<(usize, T)>();
    std::thread::scope(|s| {
        for _ in 0..workers {
            let tx = tx.clone();
            let (queue, job) = (&queue, &job);
            s.spawn(move || {
                loop {
                    let next = queue.lock().unwrap().pop();
                    let Some(i) = next else { break };
                    if tx.send((i, job(&names[i]))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut done: Vec<Option<T>> = names.iter().map(|_| None).collect();
        let mut next = 0;
        for (i, r) in rx {
            done[i] = Some(r);
            while let Some(r) = done.get_mut(next).and_then(Option::take) {
                report(&names[next], r);
                next += 1;
            }
        }
    });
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
            opts.quiet = names.len() > 1;
            println!("real-fluid backend: {}", backend.as_str());
            let mut failed = false;
            for_each_report(
                &names,
                |n| reports::run(n, &opts),
                |n, r| match r {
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
                },
            );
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
            let check = |n: &str| {
                let t0 = std::time::Instant::now();
                let checked = if against_default {
                    reports::check_report_against_default(n, &docs, &scratch, backend)
                } else {
                    reports::check_report(n, &docs, &scratch, &tol, backend)
                };
                (checked, t0.elapsed().as_secs_f64())
            };
            for_each_report(&names, check, |n, (checked, seconds)| match checked {
                Ok(c) => {
                    println!(
                        "{} {n}: {} ({seconds:.1} s)",
                        if c.passed() { "ok  " } else { "FAIL" },
                        c.summary(),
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
            });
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
