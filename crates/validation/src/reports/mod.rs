//! Validation report generators (`scripts/*-report.ts`, `scripts/lib/*`).
//!
//! Each generator re-solves its cases with the Rust solvers and writes
//! `docs/validation/<name>.md` plus its SVG figures.  The prose of the TS
//! reports is carried over as templates (`templates/<script>/tN.tmpl`,
//! extracted by `scripts/rust-port/extract-report-templates.mjs`; `{{k}}` is
//! a computed value) so the Rust reports state the same reference,
//! tolerance, units and trust levels as the TypeScript ones.
//!
//! Library API: [`list`] and [`run`]; `--check` mode is [`check_report`].
//! The `openflume-report` binary is a thin wrapper.

// The generators are line-for-line ports of the TypeScript scripts (loops,
// nested conditions and tuple-typed intermediates kept as written so each
// section can be compared with its source); the style lints that would
// restructure them are allowed here.
#![allow(
    clippy::type_complexity,
    clippy::collapsible_if,
    clippy::redundant_closure,
    clippy::manual_repeat_n,
    clippy::unnecessary_sort_by,
    clippy::manual_is_multiple_of,
    clippy::manual_strip
)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Instant;

use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};

use crate::error::{Error, Result};

pub mod cfg;
pub mod charts;
pub mod check;
pub mod jsfmt;
pub mod models;

pub mod benchmarks;
pub mod chilldown;
pub mod chilldown_check;
pub mod chilldown_solves;
pub mod choked_flow;
pub mod combustion;
pub mod compressible;
pub mod engine_balance;
pub mod fluid_transient;
pub mod hydraulics;
pub mod microfluidics;
pub mod mrs;
pub mod tank_pressurization;
pub mod tank_transient;
pub mod thermal;

/// Registry entry of one report.
#[derive(Clone, Copy, Debug)]
pub struct ReportInfo {
    /// CLI name (`openflume-report run <name>`).
    pub name: &'static str,
    /// The TypeScript generator it replaces.
    pub script: &'static str,
    /// Markdown file under the output directory.
    pub output: &'static str,
    /// Figure subdirectory under `<out>/figures`, if any.
    pub figures: Option<&'static str>,
    /// Takes minutes (the weekly CI tier); the rest run in seconds.
    pub slow: bool,
}

pub const REPORTS: &[ReportInfo] = &[
    ReportInfo {
        name: "benchmarks",
        script: "scripts/benchmarks-report.ts",
        output: "benchmarks-report.md",
        figures: None,
        slow: false,
    },
    ReportInfo {
        name: "chilldown",
        script: "scripts/chilldown-validation-report.ts",
        output: "chilldown-report.md",
        figures: Some("chilldown"),
        slow: true,
    },
    ReportInfo {
        name: "choked-flow",
        script: "scripts/choked-flow-validation-report.ts",
        output: "choked-flow-report.md",
        figures: Some("choked-flow"),
        slow: false,
    },
    ReportInfo {
        name: "combustion",
        script: "scripts/combustion-validation-report.ts",
        output: "combustion-report.md",
        figures: Some("combustion"),
        slow: true,
    },
    ReportInfo {
        name: "compressible",
        script: "scripts/compressible-validation-report.ts",
        output: "compressible-report.md",
        figures: Some("compressible"),
        slow: false,
    },
    ReportInfo {
        name: "engine-balance",
        script: "scripts/engine-balance-report.ts",
        output: "engine-balance-report.md",
        figures: Some("engine-balance"),
        slow: false,
    },
    ReportInfo {
        name: "fluid-transient",
        script: "scripts/fluid-transient-validation-report.ts",
        output: "fluid-transient-report.md",
        figures: Some("fluid-transient"),
        slow: false,
    },
    ReportInfo {
        name: "hydraulics",
        script: "scripts/hydraulics-validation-report.ts",
        output: "incompressible-hydraulics-report.md",
        figures: Some("hydraulics"),
        slow: false,
    },
    ReportInfo {
        name: "microfluidics",
        script: "scripts/microfluidics-validation-report.ts",
        output: "microfluidics-report.md",
        figures: Some("microfluidics"),
        slow: false,
    },
    ReportInfo {
        name: "mrs",
        script: "scripts/mrs-validation-report.ts",
        output: "mrs-report.md",
        figures: Some("mrs"),
        slow: true,
    },
    ReportInfo {
        name: "tank-pressurization",
        script: "scripts/tank-pressurization-validation-report.ts",
        output: "tank-self-pressurization-report.md",
        figures: Some("tank-self-pressurization"),
        slow: false,
    },
    ReportInfo {
        name: "tank-transient",
        script: "scripts/tank-transient-validation-report.ts",
        output: "tank-transient-report.md",
        figures: Some("tank"),
        slow: false,
    },
    ReportInfo {
        name: "thermal",
        script: "scripts/thermal-validation-report.ts",
        output: "thermal-network-report.md",
        figures: Some("thermal"),
        slow: false,
    },
];

/// The registered reports.
pub fn list() -> &'static [ReportInfo] {
    REPORTS
}

pub fn info(name: &str) -> Option<&'static ReportInfo> {
    REPORTS.iter().find(|r| r.name == name)
}

/// Where a run writes and how chatty it is.
#[derive(Clone, Debug)]
pub struct Options {
    /// Directory that receives `<report>.md` and `figures/…` (the repository's
    /// `docs/validation`).
    pub out_dir: PathBuf,
    pub quiet: bool,
}

impl Options {
    pub fn new(out_dir: impl Into<PathBuf>) -> Self {
        Options {
            out_dir: out_dir.into(),
            quiet: false,
        }
    }
}

/// What one run produced.
#[derive(Clone, Debug)]
pub struct RunSummary {
    pub name: &'static str,
    pub seconds: f64,
    pub files: Vec<PathBuf>,
}

/// Generation context handed to a report.
pub struct Ctx {
    pub opts: Options,
    files: RefCell<Vec<PathBuf>>,
}

impl Ctx {
    pub fn new(opts: Options) -> Self {
        Ctx {
            opts,
            files: RefCell::new(Vec::new()),
        }
    }

    pub fn log(&self, msg: impl AsRef<str>) {
        if !self.opts.quiet {
            println!("{}", msg.as_ref());
        }
    }

    /// Write `figures/<dir>/<file>`.
    pub fn write_figure(&self, dir: &str, file: &str, svg: &str) -> Result<()> {
        let d = self.opts.out_dir.join("figures").join(dir);
        write_file(&d.join(file), svg)?;
        self.files.borrow_mut().push(d.join(file));
        self.log(format!("  wrote figures/{dir}/{file}"));
        Ok(())
    }

    pub fn write_report(&self, file: &str, md: &str) -> Result<()> {
        let p = self.opts.out_dir.join(file);
        write_file(&p, md)?;
        self.files.borrow_mut().push(p);
        self.log(format!("\nwrote docs/validation/{file}"));
        Ok(())
    }
}

fn write_file(p: &Path, text: &str) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| Error::Data(format!("{}: {e}", d.display())))?;
    }
    std::fs::write(p, text).map_err(|e| Error::Data(format!("{}: {e}", p.display())))
}

/// Run one report by name.
pub fn run(name: &str, opts: &Options) -> Result<RunSummary> {
    let info = info(name).ok_or_else(|| {
        Error::Invalid(format!(
            "unknown report \"{name}\" (known: {})",
            REPORTS
                .iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    })?;
    let ctx = Ctx::new(opts.clone());
    let t0 = Instant::now();
    match info.name {
        "benchmarks" => benchmarks::generate(&ctx)?,
        "chilldown" => chilldown::generate(&ctx)?,
        "choked-flow" => choked_flow::generate(&ctx)?,
        "combustion" => combustion::generate(&ctx)?,
        "compressible" => compressible::generate(&ctx)?,
        "engine-balance" => engine_balance::generate(&ctx)?,
        "fluid-transient" => fluid_transient::generate(&ctx)?,
        "hydraulics" => hydraulics::generate(&ctx)?,
        "microfluidics" => microfluidics::generate(&ctx)?,
        "mrs" => mrs::generate(&ctx)?,
        "tank-pressurization" => tank_pressurization::generate(&ctx)?,
        "tank-transient" => tank_transient::generate(&ctx)?,
        "thermal" => thermal::generate(&ctx)?,
        other => unreachable!("registered report {other} has no generator"),
    }
    let files = ctx.files.into_inner();
    Ok(RunSummary {
        name: info.name,
        seconds: t0.elapsed().as_secs_f64(),
        files,
    })
}

/// `--check`: regenerate `name` into `scratch` and compare it with the
/// committed report under `committed`.
pub fn check_report(
    name: &str,
    committed: &Path,
    scratch: &Path,
    tol: &check::Tolerances,
) -> Result<check::Comparison> {
    let info = info(name).ok_or_else(|| Error::Invalid(format!("unknown report \"{name}\"")))?;
    let mut opts = Options::new(scratch);
    opts.quiet = true;
    run(name, &opts)?;
    let old = std::fs::read_to_string(committed.join(info.output))
        .map_err(|e| Error::Data(format!("{}: {e}", info.output)))?;
    let new = std::fs::read_to_string(scratch.join(info.output))
        .map_err(|e| Error::Data(format!("{}: {e}", info.output)))?;
    Ok(if info.name == "chilldown" {
        // The subcooled-LN₂ rows are numerically chaotic (see chilldown_check).
        chilldown_check::compare(&old, &new, tol)
    } else {
        check::compare_markdown(&old, &new, tol)
    })
}

/// Fill the `{{k}}` slots of a template extracted from a TypeScript report.
/// Panics on a missing slot (a violated internal invariant, not user input).
pub fn render(template: &str, slots: &[String]) -> String {
    let mut out = String::with_capacity(template.len() + 1024);
    let mut rest = template;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 2..];
        let j = tail.find("}}").expect("unterminated template slot");
        let k: usize = tail[..j].parse().expect("template slot index");
        out.push_str(&slots[k]);
        rest = &tail[j + 2..];
    }
    out.push_str(rest);
    out
}

/// Replace `${…}` placeholder-free helpers: validate and solve a steady
/// network (the scripts' `runSolve`).
pub fn solve_steady(cfg: &NetworkConfig) -> Result<SteadyResult> {
    openflume_core::solver::solve_steady(cfg, Default::default())
        .map_err(|e| Error::Network(e.to_string()))
}

pub fn solve_transient(cfg: &NetworkConfig) -> Result<TransientResult> {
    openflume_core::transient::solve_transient(cfg, Default::default())
        .map_err(|e| Error::Network(e.to_string()))
}

/// `Array.prototype.join` of displayable items.
pub fn join<T: ToString>(items: impl IntoIterator<Item = T>, sep: &str) -> String {
    items
        .into_iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(sep)
}

/// `Math.max(...xs)` (NaN-poisoning like JS; `-Infinity` for an empty list).
pub fn max_of(xs: &[f64]) -> f64 {
    let mut m = f64::NEG_INFINITY;
    for &x in xs {
        if x.is_nan() {
            return f64::NAN;
        }
        if x > m {
            m = x;
        }
    }
    m
}

/// `Math.min(...xs)`.
pub fn min_of(xs: &[f64]) -> f64 {
    let mut m = f64::INFINITY;
    for &x in xs {
        if x.is_nan() {
            return f64::NAN;
        }
        if x < m {
            m = x;
        }
    }
    m
}

/// `pct` of the reports: signed percentage with a Unicode minus.
pub fn pct(x: f64, d: usize) -> String {
    format!(
        "{}{} %",
        if x >= 0.0 { "+" } else { "−" },
        jsfmt::fixed((x * 100.0).abs(), d)
    )
}
