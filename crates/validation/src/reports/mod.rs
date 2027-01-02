//! Validation report generators.
//!
//! Each generator re-solves its cases and writes `docs/validation/<name>.md`
//! plus its SVG figures.  The prose lives in templates
//! (`templates/<report>/tN.tmpl`; `{{k}}` is a computed value).  Edit a
//! template, regenerate with `openflume-report run <name>`, and commit the
//! template and the report together: `openflume-report check` compares prose
//! exactly.
//!
//! Library API: [`list`] and [`run`]; `--check` mode is [`check_report`].
//! The `openflume-report` binary is a thin wrapper.

// The generators follow the TypeScript report scripts line for line (loops,
// nested conditions and tuple-typed intermediates as written, so each section
// can be compared with its reference and the reports stay byte-identical); the
// style lints that would restructure them are allowed here.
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
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use openflume_core::fluid_assignment::network_uses_real_fluid;
use openflume_core::schema::{FluidModelKind, NetworkConfig, SteadyResult, TransientResult};

use crate::error::{Error, Result};
use crate::real_fluid::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend, REFERENCE_BACKEND};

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
pub mod mixture_tank;
pub mod mrs;
pub mod tank_pressurization;
pub mod tank_transient;
pub mod thermal;
pub mod two_zone_tank;

/// Held by a report while its own thread pool solves, so that one pool runs at
/// a time in the process.  Each pool (chilldown, MRS) already fills the
/// machine; reports generated at once would otherwise share its cores several
/// times over, and a chilldown solve would reach its wall-time limit because of
/// the other reports rather than its own cost.
pub(crate) fn solve_pool_lock() -> MutexGuard<'static, ()> {
    static POOL: Mutex<()> = Mutex::new(());
    // The lock guards no data: a pool that panicked leaves nothing to distrust.
    POOL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registry entry of one report.
#[derive(Clone, Copy, Debug)]
pub struct ReportInfo {
    /// CLI name (`openflume-report run <name>`).
    pub name: &'static str,
    /// The TypeScript reference script of the report, or the generator
    /// itself for a report with no TypeScript original.
    pub script: &'static str,
    /// Markdown file under the output directory.
    pub output: &'static str,
    /// Figure subdirectory under `<out>/figures`, if any.
    pub figures: Option<&'static str>,
    /// Takes minutes (the weekly CI tier); the rest run in seconds.
    pub slow: bool,
    /// Real fluids of the model under test (solved networks and the
    /// post-processing of their states), evaluated on the report's
    /// [`Options::backend`]; empty when the report solves no real-fluid
    /// network.  Printed in the report's provenance line.
    pub real_fluids: &'static [&'static str],
    /// The report's real-fluid evaluations that are references, data QC or
    /// experiment-derived solve inputs and therefore stay on
    /// [`REFERENCE_BACKEND`] (see `crate::real_fluid`); `None` if there are
    /// none.
    pub heos_references: Option<&'static str>,
}

pub const REPORTS: &[ReportInfo] = &[
    ReportInfo {
        name: "benchmarks",
        script: "scripts/benchmarks-report.ts",
        output: "benchmarks-report.md",
        figures: None,
        slow: false,
        real_fluids: &["ParaHydrogen"],
        heos_references: None,
    },
    ReportInfo {
        name: "chilldown",
        script: "scripts/chilldown-validation-report.ts",
        output: "chilldown-report.md",
        figures: Some("chilldown"),
        slow: true,
        real_fluids: &["Nitrogen", "ParaHydrogen"],
        heos_references: Some(
            "the saturation pressure at the measured inlet temperature of subcooled LN₂ at 61.74 psia",
        ),
    },
    ReportInfo {
        name: "choked-flow",
        script: "scripts/choked-flow-validation-report.ts",
        output: "choked-flow-report.md",
        figures: Some("choked-flow"),
        slow: false,
        real_fluids: &["Nitrogen", "Methane", "ParaHydrogen"],
        heos_references: Some(
            "the HEM reference flux, the transcription QC of the tabulated vapour pressures, the inlet-regime split, P_v/P₀ and T₀/T_c of the data points, and the vapour pressures, densities and flow guesses that set up each solve",
        ),
    },
    ReportInfo {
        name: "combustion",
        script: "scripts/combustion-validation-report.ts",
        output: "combustion-report.md",
        figures: Some("combustion"),
        slow: true,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "compressible",
        script: "scripts/compressible-validation-report.ts",
        output: "compressible-report.md",
        figures: Some("compressible"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "engine-balance",
        script: "scripts/engine-balance-report.ts",
        output: "engine-balance-report.md",
        figures: Some("engine-balance"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "fluid-transient",
        script: "scripts/fluid-transient-validation-report.ts",
        output: "fluid-transient-report.md",
        figures: Some("fluid-transient"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "hydraulics",
        script: "scripts/hydraulics-validation-report.ts",
        output: "incompressible-hydraulics-report.md",
        figures: Some("hydraulics"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "microfluidics",
        script: "scripts/microfluidics-validation-report.ts",
        output: "microfluidics-report.md",
        figures: Some("microfluidics"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "mixture-tank",
        script: "crates/validation/src/reports/mixture_tank.rs",
        output: "mixture-tank-report.md",
        figures: Some("mixture-tank"),
        slow: false,
        real_fluids: &["Helium"],
        heos_references: Some(
            "the RK4 reference of the lumped ullage equations and its inflow enthalpy",
        ),
    },
    ReportInfo {
        name: "mrs",
        script: "scripts/mrs-validation-report.ts",
        output: "mrs-report.md",
        figures: Some("mrs"),
        slow: true,
        real_fluids: &["R21"],
        heos_references: None,
    },
    ReportInfo {
        name: "tank-pressurization",
        script: "scripts/tank-pressurization-validation-report.ts",
        output: "tank-self-pressurization-report.md",
        figures: Some("tank-self-pressurization"),
        slow: false,
        real_fluids: &["ParaHydrogen"],
        heos_references: Some("the analytic homogeneous rise rate and the initial saturated state"),
    },
    ReportInfo {
        name: "tank-transient",
        script: "scripts/tank-transient-validation-report.ts",
        output: "tank-transient-report.md",
        figures: Some("tank"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "thermal",
        script: "scripts/thermal-validation-report.ts",
        output: "thermal-network-report.md",
        figures: Some("thermal"),
        slow: false,
        real_fluids: &[],
        heos_references: None,
    },
    ReportInfo {
        name: "two-zone-tank",
        script: "crates/validation/src/reports/two_zone_tank.rs",
        output: "two-zone-tank-report.md",
        figures: None,
        slow: false,
        real_fluids: &["ParaHydrogen", "NitrousOxide"],
        heos_references: Some(
            "the analytic homogeneous rise rate, the bounds of Van Dresar & Haberbusch and the initial saturated states",
        ),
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
    /// Real-fluid backend of the model under test (`openflume-report
    /// --backend`); [`DEFAULT_REAL_FLUID_BACKEND`] unless asked otherwise.
    pub backend: PropertyBackend,
}

impl Options {
    pub fn new(out_dir: impl Into<PathBuf>) -> Self {
        Options {
            out_dir: out_dir.into(),
            quiet: false,
            backend: DEFAULT_REAL_FLUID_BACKEND,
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
    /// The report being generated (its provenance line).
    pub info: &'static ReportInfo,
    files: RefCell<Vec<PathBuf>>,
}

impl Ctx {
    pub fn new(opts: Options, info: &'static ReportInfo) -> Self {
        Ctx {
            opts,
            info,
            files: RefCell::new(Vec::new()),
        }
    }

    /// Real-fluid backend of the model under test.
    pub fn backend(&self) -> PropertyBackend {
        self.opts.backend
    }

    /// Steady solve of `cfg` with its real fluids on [`Ctx::backend`].
    pub fn solve_steady(&self, cfg: &NetworkConfig) -> Result<SteadyResult> {
        solve_steady(&crate::real_fluid::with_backend(cfg, self.backend()))
    }

    /// Transient solve of `cfg` with its real fluids on [`Ctx::backend`].
    pub fn solve_transient(&self, cfg: &NetworkConfig) -> Result<TransientResult> {
        solve_transient(&crate::real_fluid::with_backend(cfg, self.backend()))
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
        let md = with_provenance(md, &provenance_line(self.info, self.backend()))?;
        write_file(&p, &md)?;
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
    let ctx = Ctx::new(opts.clone(), info);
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
        "mixture-tank" => mixture_tank::generate(&ctx)?,
        "mrs" => mrs::generate(&ctx)?,
        "tank-pressurization" => tank_pressurization::generate(&ctx)?,
        "tank-transient" => tank_transient::generate(&ctx)?,
        "thermal" => thermal::generate(&ctx)?,
        "two-zone-tank" => two_zone_tank::generate(&ctx)?,
        other => unreachable!("registered report {other} has no generator"),
    }
    let files = ctx.files.into_inner();
    Ok(RunSummary {
        name: info.name,
        seconds: t0.elapsed().as_secs_f64(),
        files,
    })
}

/// The real-fluid backend the committed copy of report `name` under
/// `committed` was generated with, from its provenance line.  A report
/// without the line predates it (before 0.5.0), when HEOS was the only
/// backend.
pub fn committed_backend(name: &str, committed: &Path) -> Result<PropertyBackend> {
    let info = info(name).ok_or_else(|| Error::Invalid(format!("unknown report \"{name}\"")))?;
    let text = std::fs::read_to_string(committed.join(info.output))
        .map_err(|e| Error::Data(format!("{}: {e}", info.output)))?;
    let line = text
        .lines()
        .find(|l| l.starts_with(check::PROVENANCE_PREFIX));
    Ok(match check::provenance_backend(line) {
        "tabular" => PropertyBackend::Tabular,
        // "none": no real fluid, the backend does not matter.
        _ => PropertyBackend::Heos,
    })
}

/// `--check`: regenerate `name` into `scratch` on `backend` and compare it
/// with the committed report under `committed`, which must be evidence of
/// the same backend (its provenance line; a report without one predates
/// 0.5.0 and is HEOS evidence; a report without real fluids matches any
/// backend).  Cross-backend comparisons go through
/// [`check_report_against_default`].
pub fn check_report(
    name: &str,
    committed: &Path,
    scratch: &Path,
    tol: &check::Tolerances,
    backend: PropertyBackend,
) -> Result<check::Comparison> {
    let info = info(name).ok_or_else(|| Error::Invalid(format!("unknown report \"{name}\"")))?;
    let committed_is = committed_evidence(info, committed)?;
    if let Some(b) = committed_is {
        if b != backend {
            return Err(Error::Invalid(format!(
                "{}: the committed report is {} evidence; check it with --backend {}, or cross-check {} against it with --against-default",
                info.output,
                b.as_str(),
                b.as_str(),
                backend.as_str()
            )));
        }
    }
    regenerate_and_compare(info, committed, scratch, tol, backend, false)
}

/// The weekly HEOS evidence without committed HEOS reports: regenerate
/// `name` on `backend` (not the default) and compare it with the committed
/// default-backend report under [`check::Tolerances::cross_backend`]: every
/// gate, verdict, mark and flag identical, every number outside the
/// chilldown report's chaotic units within one printed digit or 1e-5
/// relative, and the chilldown ensemble bands on both.
pub fn check_report_against_default(
    name: &str,
    committed: &Path,
    scratch: &Path,
    backend: PropertyBackend,
) -> Result<check::Comparison> {
    let info = info(name).ok_or_else(|| Error::Invalid(format!("unknown report \"{name}\"")))?;
    if backend == DEFAULT_REAL_FLUID_BACKEND {
        return Err(Error::Invalid(format!(
            "--against-default compares another backend with the default ({}); use plain check for the default",
            backend.as_str()
        )));
    }
    if let Some(b) = committed_evidence(info, committed)? {
        if b != DEFAULT_REAL_FLUID_BACKEND {
            return Err(Error::Invalid(format!(
                "{}: the committed report is {} evidence, not default-backend ({}) evidence",
                info.output,
                b.as_str(),
                DEFAULT_REAL_FLUID_BACKEND.as_str()
            )));
        }
    }
    regenerate_and_compare(
        info,
        committed,
        scratch,
        &check::Tolerances::cross_backend(),
        backend,
        true,
    )
}

/// The backend the committed report is evidence of; `None` for a report
/// without real fluids.
fn committed_evidence(info: &ReportInfo, committed: &Path) -> Result<Option<PropertyBackend>> {
    if info.real_fluids.is_empty() {
        return Ok(None);
    }
    committed_backend(info.name, committed).map(Some)
}

fn regenerate_and_compare(
    info: &'static ReportInfo,
    committed: &Path,
    scratch: &Path,
    tol: &check::Tolerances,
    backend: PropertyBackend,
    cross_backend: bool,
) -> Result<check::Comparison> {
    let mut opts = Options::new(scratch);
    opts.quiet = true;
    opts.backend = backend;
    run(info.name, &opts)?;
    let old = std::fs::read_to_string(committed.join(info.output))
        .map_err(|e| Error::Data(format!("{}: {e}", info.output)))?;
    let new = std::fs::read_to_string(scratch.join(info.output))
        .map_err(|e| Error::Data(format!("{}: {e}", info.output)))?;
    let cmp = if info.name == "chilldown" && cross_backend {
        // Also without the solves that did not converge (check::Tolerances::cross_backend).
        chilldown_check::compare_cross_backend(&old, &new, tol)
    } else if info.name == "chilldown" {
        // The subcooled-LN₂ rows are numerically chaotic (see chilldown_check).
        chilldown_check::compare(&old, &new, tol)
    } else {
        check::compare_markdown(&old, &new, tol)
    };
    if cmp.provenance_new.as_deref() != Some(provenance_line(info, backend).as_str()) {
        return Err(Error::Invalid(format!(
            "{}: regenerated report does not state its real-fluid backend",
            info.output
        )));
    }
    Ok(cmp)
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

/// The provenance line a report carries after its "Generated by" paragraph:
/// which backend evaluated its real fluids (see `crate::real_fluid`).
/// `check` reads it back ([`check::PROVENANCE_PREFIX`]).
pub fn provenance_line(info: &ReportInfo, backend: PropertyBackend) -> String {
    use crate::real_fluid::describe;
    if info.real_fluids.is_empty() {
        return format!(
            "{} none (this report solves no real-fluid network).",
            check::PROVENANCE_PREFIX
        );
    }
    let mut line = format!(
        "{} {} for {}",
        check::PROVENANCE_PREFIX,
        describe(backend),
        info.real_fluids.join(", ")
    );
    if let Some(r) = info.heos_references {
        if backend == REFERENCE_BACKEND {
            line.push_str(&format!(" (also for {r})"));
        } else {
            line.push_str(&format!("; {r} on {}", describe(REFERENCE_BACKEND)));
        }
    }
    line.push('.');
    line
}

/// Insert `line` as the last line of the report's "Generated by" paragraph.
fn with_provenance(md: &str, line: &str) -> Result<String> {
    let lines: Vec<&str> = md.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("Generated by"))
        .ok_or_else(|| Error::Invalid("report has no \"Generated by\" paragraph".into()))?;
    let end = lines[start..]
        .iter()
        .position(|l| l.trim().is_empty())
        .map_or(lines.len(), |i| start + i);
    let mut out: Vec<&str> = Vec::with_capacity(lines.len() + 1);
    out.extend(&lines[..end]);
    out.push(line);
    out.extend(&lines[end..]);
    let mut s = out.join("\n");
    if md.ends_with('\n') {
        s.push('\n');
    }
    Ok(s)
}

/// A real-fluid network must name its backend before a report solves it
/// ([`Ctx::solve_steady`] / [`Ctx::solve_transient`] pin the report's), so
/// that no report silently runs a backend its provenance line does not
/// state.
fn require_explicit_backend(cfg: &NetworkConfig) -> Result<()> {
    if !network_uses_real_fluid(cfg) {
        return Ok(());
    }
    let mut specs = vec![&cfg.fluid];
    if let Some(f) = &cfg.fluids {
        specs.extend(f.values());
    }
    for spec in specs {
        if spec.model == FluidModelKind::RealFluid
            && !spec
                .params
                .as_ref()
                .is_some_and(|p| p.contains_key(PropertyBackend::PARAM))
        {
            return Err(Error::Invalid(format!(
                "\"{}\": a report solved a real-fluid network without an explicit params.backend (use Ctx::solve_steady / Ctx::solve_transient)",
                cfg.meta.name
            )));
        }
    }
    Ok(())
}

/// Validate and solve a steady network (the scripts' `runSolve`).  A
/// real-fluid network must carry an explicit backend
/// ([`Ctx::solve_steady`]).
pub fn solve_steady(cfg: &NetworkConfig) -> Result<SteadyResult> {
    require_explicit_backend(cfg)?;
    openflume_core::solver::solve_steady(cfg, Default::default())
        .map_err(|e| Error::Network(e.to_string()))
}

/// Transient counterpart of [`solve_steady`].
pub fn solve_transient(cfg: &NetworkConfig) -> Result<TransientResult> {
    require_explicit_backend(cfg)?;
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
