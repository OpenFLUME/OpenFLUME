//! `openflume`: solve, validate, convert, sweep and serve OpenFLUME models.
//!
//! Exit codes: 0 ok; 1 a solve did not converge (or the solver failed);
//! 2 invalid input (unreadable or unparsable model, failed validation, bad
//! arguments); 130 interrupted by Ctrl-C.

use std::ffi::OsStr;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::builder::TypedValueParser;
use clap::{Args, Parser, Subcommand, ValueEnum};
use openflume_cli::assign::{Assignment, apply_to_config};
use openflume_cli::error::{ExitStatus, ModelError, SolveError};
use openflume_cli::examples;
use openflume_cli::model::{self, Format, LoadedModel};
use openflume_cli::output;
use openflume_cli::props::{self, Inputs, PropError, PropValue};
use openflume_cli::run::{Progress, SolveOptions, mode_name, mode_override_warning, solve};
use openflume_cli::serve::{self, Server, ServerConfig};
use openflume_cli::sweep::{Combine, SweepOptions, SweepParam, SweepSpec, run_sweep};
use openflume_core::diagnostics::{
    SolverDiagnostics, get_solver_diagnostics, reset_solver_diagnostics,
};
use openflume_core::fluid_assignment::{each_fluid_spec, set_real_fluid_backend};
use openflume_core::fluids::{FluidModel, PropertyBackend, create_fluid_model};
use openflume_core::model_advisor::transport_model_warnings;
use openflume_core::schema::FluidModelKind;
use openflume_core::schema::{NetworkConfig, SolveMode};
use openflume_core::solver::CancelToken;
use openflume_core::validate::validate_network;
use openflume_core::variants::resolve_variant;
use serde_json::{Value, json};

#[derive(Parser)]
#[command(
    name = "openflume",
    version,
    about = "OpenFLUME thermal-fluid network solver",
    long_about = "Solve, validate, convert, sweep and serve OpenFLUME models.\n\n\
        A MODEL is a .fn or .json file, `-` for stdin, or `example:SLUG` for a built-in example.\n\
        All quantities are SI (Pa, K, kg/s, m, J/kg).\n\n\
        Exit codes: 0 ok, 1 not converged, 2 invalid input, 130 interrupted.",
    propagate_version = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Solve a model (steady or transient) and print or write the result
    Solve(SolveArgs),
    /// Check a model and list every problem
    Validate(ValidateArgs),
    /// Convert between the .fn text format and JSON
    Convert(ConvertArgs),
    /// The built-in example models
    #[command(subcommand)]
    Examples(ExamplesCmd),
    /// The fluid catalogue and property evaluation
    #[command(subcommand)]
    Fluids(FluidsCmd),
    /// Solve a model over a set of parameter values, in parallel
    Sweep(SweepArgs),
    /// Serve the web build and the component library on localhost
    Serve(ServeArgs),
}

/// Options that derive the model to run from the file.
#[derive(Args)]
struct ModelArgs {
    /// Model file (.fn or .json), `-` for stdin, or `example:SLUG`
    #[arg(value_parser = ModelSourceParser)]
    model: ModelSource,
    /// Run the named variant (its id or name) instead of the base network
    #[arg(long, value_name = "NAME")]
    variant: Option<String>,
    /// Override a value: PATH=VALUE, e.g. `branches[o].component.cd=0.65` or
    /// `settings.endTime=2` (repeatable; applied after --variant). VALUE is
    /// JSON when it parses, else a string.
    #[arg(long = "set", value_name = "PATH=VALUE", value_parser = Assignment::parse)]
    set: Vec<Assignment>,
}

#[derive(Args)]
struct SolveArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// Solve mode (default: the model's settings.mode)
    #[arg(long, value_enum)]
    mode: Option<ModeArg>,
    /// Print the full result as JSON
    #[arg(long, conflicts_with = "csv")]
    json: bool,
    /// Print the result as CSV (steady: kind,id,quantity,value; transient: one column per history)
    #[arg(long)]
    csv: bool,
    /// Single-line JSON (with --json)
    #[arg(long, requires = "json")]
    compact: bool,
    /// Write the result here instead of stdout
    #[arg(long, short = 'o', value_name = "FILE")]
    out: Option<PathBuf>,
    /// No progress on stderr
    #[arg(long, short = 'q')]
    quiet: bool,
    /// Property backend for every real fluid of the model, overriding the
    /// file's `fluid.params.backend` (default: tabular)
    #[arg(long, value_enum)]
    backend: Option<BackendArg>,
    /// Report the solver diagnostics (clamps, property fallbacks, tabular
    /// table hits and HEOS fallbacks by reason): a `diagnostics` key with
    /// --json, else a block on stderr
    #[arg(long)]
    diagnostics: bool,
}

#[derive(Args)]
struct ValidateArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// Machine-readable result: {"valid": bool, "errors": [...]}
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ConvertArgs {
    /// Input (.fn or .json), or `-` for stdin
    input: PathBuf,
    /// Output format (default: the opposite of the input; or by --out's extension)
    #[arg(long, value_enum)]
    to: Option<FormatArg>,
    /// Write here instead of stdout
    #[arg(long, short = 'o', value_name = "FILE")]
    out: Option<PathBuf>,
}

#[derive(Subcommand)]
enum ExamplesCmd {
    /// List the examples
    List {
        #[arg(long)]
        json: bool,
    },
    /// Print an example (by slug or name) to stdout
    Show {
        slug: String,
        #[arg(long, value_enum, default_value = "fn")]
        format: FormatArg,
    },
    /// Write an example to a file (never overwrites unless --force)
    Write {
        slug: String,
        /// Output file (default: SLUG.fn / .json in --dir)
        #[arg(long, short = 'o', value_name = "FILE")]
        out: Option<PathBuf>,
        /// Output directory
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        #[arg(long, value_enum, default_value = "fn")]
        format: FormatArg,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum FluidsCmd {
    /// List the CoolProp HEOS fluid catalogue (or, with --incomp, the INCOMP coolants)
    List {
        /// Only the curated, solver-tested favourites
        #[arg(long, conflicts_with = "incomp")]
        curated: bool,
        /// The CoolProp INCOMP library (model incompCoolant): basis, T and concentration ranges
        #[arg(long)]
        incomp: bool,
        #[arg(long)]
        json: bool,
    },
    /// Evaluate fluid properties at a state
    Props(Box<PropsArgs>),
}

#[derive(Args)]
struct PropsArgs {
    /// Real fluid name or alias (e.g. Nitrogen, N2, R134a), or an INCOMP coolant as
    /// INCOMP::NAME[-PCT%] (e.g. INCOMP::MPG-40%, INCOMP::T66); omit with --model
    name: Option<String>,
    /// Analytic model instead of a real fluid
    #[arg(long, value_name = "MODEL", conflicts_with = "name")]
    model: Option<String>,
    /// Preset of the analytic model (water, air, waterExpandable)
    #[arg(long)]
    preset: Option<String>,
    /// Analytic model parameter KEY=NUMBER (repeatable), e.g. --param R=287
    #[arg(long = "param", value_name = "KEY=NUMBER")]
    params: Vec<String>,
    /// Pressure (Pa)
    #[arg(short = 'P', long, allow_negative_numbers = true)]
    pressure: Option<f64>,
    /// Temperature (K)
    #[arg(short = 'T', long, allow_negative_numbers = true)]
    temperature: Option<f64>,
    /// Specific enthalpy (J/kg)
    #[arg(short = 'H', long, allow_negative_numbers = true)]
    enthalpy: Option<f64>,
    /// Vapour quality (-)
    #[arg(short = 'Q', long, allow_negative_numbers = true)]
    quality: Option<f64>,
    /// Properties to evaluate (comma-separated method names); default depends on the inputs
    #[arg(long, value_delimiter = ',')]
    prop: Vec<String>,
    /// Property backend of a real fluid (default: tabular); a --mixture is always heos
    #[arg(long, value_enum, conflicts_with = "model")]
    backend: Option<BackendArg>,
    /// Dalton mixture of real fluids on HEOS, NAME:VALUE,... (e.g.
    /// Helium:0.1,NitrousOxide:0.9); the values are mass fractions summing to 1
    /// unless --mole-fractions or --partial-pressures
    #[arg(
        long,
        value_name = "NAME:VALUE,...",
        conflicts_with_all = ["name", "model", "preset", "params", "quality", "prop"]
    )]
    mixture: Option<String>,
    /// The --mixture values are mole fractions summing to 1
    #[arg(long, requires = "mixture", conflicts_with = "partial_pressures")]
    mole_fractions: bool,
    /// The --mixture values are partial pressures (Pa) at -T; the pressure is their sum
    #[arg(long, requires = "mixture")]
    partial_pressures: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct SweepArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// A swept parameter: PATH=v1,v2,... or PATH=lin:START:STOP:N or PATH=log:START:STOP:N
    /// (repeatable; every combination runs unless --zip)
    #[arg(long = "param", value_name = "PATH=VALUES")]
    params: Vec<String>,
    /// Take the i-th value of every parameter together instead of every combination
    #[arg(long)]
    zip: bool,
    /// A JSON sweep spec (see docs/cli.md); --param/--zip/--mode/--output extend or override it
    #[arg(long, value_name = "FILE")]
    spec: Option<PathBuf>,
    /// Solve mode (default: the model's settings.mode)
    #[arg(long, value_enum)]
    mode: Option<ModeArg>,
    /// An output column: TABLE.ID.QUANTITY[:final|first|min|max|mean] (repeatable;
    /// default: every node pressure and branch mdot)
    #[arg(long = "output", value_name = "SELECTOR")]
    outputs: Vec<String>,
    /// Worker threads (default: all cores)
    #[arg(long, short = 'j')]
    threads: Option<usize>,
    /// Print JSON instead of CSV
    #[arg(long)]
    json: bool,
    /// Include every case's full result in the JSON
    #[arg(long, requires = "json")]
    keep_results: bool,
    /// Write the table here instead of stdout
    #[arg(long, short = 'o', value_name = "FILE")]
    out: Option<PathBuf>,
    /// No progress on stderr
    #[arg(long, short = 'q')]
    quiet: bool,
}

#[derive(Args)]
struct ServeArgs {
    /// Directory to serve (the wasm web build) [default: ./dist if it holds a
    /// build, else crates/app/dist of the enclosing checkout]
    #[arg(long, env = "DIST_DIR", value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Component library root (*.component.rhai files) [default:
    /// library/components of the enclosing checkout, else of the current directory]
    #[arg(long, env = "LIBRARY_DIR", value_name = "DIR")]
    library: Option<PathBuf>,
    /// Bind address. Anything but loopback disables component creation
    /// unless --allow-remote-writes is also given. (Not read from `HOST`,
    /// which containers and shells often set for other purposes.)
    #[arg(long, env = "OPENFLUME_HOST", default_value = serve::DEFAULT_HOST)]
    host: String,
    /// TCP port; 0 binds a free port, named on the first stdout line.
    #[arg(long, env = "PORT", default_value_t = serve::DEFAULT_PORT)]
    port: u16,
    /// Enable POST /api/library/components on a non-loopback bind. Anyone who
    /// can reach the port can then add code to your library.
    #[arg(long, env = "ALLOW_REMOTE_WRITES")]
    allow_remote_writes: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum BackendArg {
    /// Bicubic (P, h) tables over HEOS, HEOS where the tables do not serve
    Tabular,
    /// The Helmholtz-energy EOS directly (CoolProp HEOS)
    Heos,
}

impl From<BackendArg> for PropertyBackend {
    fn from(b: BackendArg) -> PropertyBackend {
        match b {
            BackendArg::Tabular => PropertyBackend::Tabular,
            BackendArg::Heos => PropertyBackend::Heos,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Steady,
    Transient,
}

impl From<ModeArg> for SolveMode {
    fn from(m: ModeArg) -> SolveMode {
        match m {
            ModeArg::Steady => SolveMode::Steady,
            ModeArg::Transient => SolveMode::Transient,
        }
    }
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum FormatArg {
    Fn,
    Json,
}

impl From<FormatArg> for Format {
    fn from(f: FormatArg) -> Format {
        match f {
            FormatArg::Fn => Format::Fn,
            FormatArg::Json => Format::Json,
        }
    }
}

/// A failure with the exit code it maps to.
struct Failure {
    status: ExitStatus,
    message: String,
}

impl Failure {
    fn invalid(message: impl Into<String>) -> Failure {
        Failure {
            status: ExitStatus::InvalidInput,
            message: message.into(),
        }
    }

    fn failed(message: impl Into<String>) -> Failure {
        Failure {
            status: ExitStatus::NotConverged,
            message: message.into(),
        }
    }
}

impl From<ModelError> for Failure {
    fn from(e: ModelError) -> Failure {
        Failure::invalid(e.to_string())
    }
}

type Outcome = Result<ExitStatus, Failure>;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let status = match run(cli.command) {
        Ok(status) => status,
        Err(f) => {
            eprintln!("error: {}", f.message);
            f.status
        }
    };
    status.into()
}

fn run(command: Command) -> Outcome {
    match command {
        Command::Solve(a) => cmd_solve(a),
        Command::Validate(a) => cmd_validate(a),
        Command::Convert(a) => cmd_convert(a),
        Command::Examples(c) => cmd_examples(c),
        Command::Fluids(c) => cmd_fluids(c),
        Command::Sweep(a) => cmd_sweep(a),
        Command::Serve(a) => cmd_serve(a),
    }
}

// ── shared plumbing ────────────────────────────────────────────────────────

/// Where the `MODEL` argument says the model comes from.
#[derive(Debug, Clone)]
enum ModelSource {
    Stdin,
    /// A built-in example, by slug or name.
    Example(String),
    Path(PathBuf),
}

/// Reads the argument as an `OsStr`: a path need not be UTF-8.
#[derive(Clone)]
struct ModelSourceParser;

impl TypedValueParser for ModelSourceParser {
    type Value = ModelSource;

    fn parse_ref(
        &self,
        _cmd: &clap::Command,
        _arg: Option<&clap::Arg>,
        value: &OsStr,
    ) -> Result<ModelSource, clap::Error> {
        Ok(if value == "-" {
            ModelSource::Stdin
        } else if let Some(slug) = value.to_str().and_then(|v| v.strip_prefix("example:")) {
            ModelSource::Example(slug.to_string())
        } else {
            ModelSource::Path(PathBuf::from(value))
        })
    }
}

impl ModelSource {
    fn load(&self) -> Result<LoadedModel, Failure> {
        match self {
            ModelSource::Stdin => Ok(model::load_path(Path::new("-"))?),
            ModelSource::Example(slug) => {
                let info = examples::find(slug).ok_or_else(|| unknown_example(slug))?;
                Ok(model::load_str(examples::source(info), Format::Fn)?)
            }
            ModelSource::Path(path) => Ok(model::load_path(path)?),
        }
    }
}

fn unknown_example(key: &str) -> Failure {
    let slugs: Vec<&str> = examples::list().iter().map(|e| e.slug.as_str()).collect();
    Failure::invalid(format!(
        "unknown example \"{key}\"; available: {}",
        slugs.join(", ")
    ))
}

/// Load the model and apply `--variant` and `--set`. Validation issues are
/// returned, not raised, so each command decides what to do with them.
fn prepare(args: &ModelArgs) -> Result<(NetworkConfig, Vec<String>), Failure> {
    let LoadedModel { config, mut issues } = args.model.load()?;
    let mut config = config;
    let mut changed = false;
    if let Some(name) = &args.variant {
        let spec = config
            .variants
            .as_ref()
            .and_then(|vs| vs.iter().find(|v| v.id == *name || v.name == *name))
            .cloned();
        let Some(spec) = spec else {
            let names: Vec<String> = config
                .variants
                .iter()
                .flatten()
                .map(|v| format!("{} ({})", v.name, v.id))
                .collect();
            return Err(Failure::invalid(format!(
                "no variant \"{name}\" in the model{}",
                if names.is_empty() {
                    " (it has none)".to_string()
                } else {
                    format!("; available: {}", names.join(", "))
                }
            )));
        };
        let resolved = resolve_variant(&config, Some(&spec))
            .map_err(|e| Failure::invalid(format!("variant \"{name}\": {e}")))?;
        for id in &resolved.dangling_ids {
            eprintln!("warning: variant \"{name}\" patches \"{id}\", which is not in the network");
        }
        config = resolved.config;
        changed = true;
    }
    if !args.set.is_empty() {
        config = apply_to_config(&config, &args.set)?;
        changed = true;
    }
    if changed {
        issues = validate_network(&config);
    }
    Ok((config, issues))
}

/// Advisory model warnings (`model_advisor::transport_model_warnings`,
/// `validate::controllers::controller_warnings`,
/// `validate::solver_settings::solver_settings_warnings`): the model is
/// runnable, but part of the answer rests on a fallback or a setting cannot
/// be met.
fn model_warnings(config: &NetworkConfig) -> Vec<String> {
    transport_model_warnings(config)
        .into_iter()
        .chain(openflume_core::validate::incomp::incomp_coolant_warnings(
            config,
        ))
        .map(|w| w.message)
        .chain(
            openflume_core::validate::controllers::controller_warnings(config)
                .iter()
                .chain(&openflume_core::validate::solver_settings::solver_settings_warnings(config))
                .map(ToString::to_string),
        )
        .collect()
}

fn print_issues(issues: &[String]) {
    eprintln!(
        "error: the model failed validation ({} error{}):",
        issues.len(),
        if issues.len() == 1 { "" } else { "s" }
    );
    for issue in issues {
        eprintln!("  - {issue}");
    }
}

fn write_output(out: Option<&Path>, text: &str) -> Result<(), Failure> {
    match out {
        Some(path) => std::fs::write(path, text)
            .map_err(|e| Failure::invalid(format!("{}: {e}", path.display()))),
        None => {
            let mut stdout = std::io::stdout().lock();
            // A closed pipe (`| head`) is not an error worth reporting.
            let _ = stdout.write_all(text.as_bytes());
            Ok(())
        }
    }
}

/// Cancel `token` on Ctrl-C; returns whether the handler was installed.
fn install_ctrlc(token: &CancelToken) {
    let token = token.clone();
    // Only fails when a handler is already set (a second call in-process).
    let _ = ctrlc::set_handler(move || token.cancel());
}

/// Throttled one-line progress on stderr (a terminal only).
struct Reporter {
    enabled: bool,
    last: Option<Instant>,
}

impl Reporter {
    fn new(quiet: bool) -> Reporter {
        Reporter {
            enabled: !quiet && std::io::stderr().is_terminal(),
            last: None,
        }
    }

    fn report(&mut self, p: Progress) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        if self
            .last
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(100))
        {
            return;
        }
        self.last = Some(now);
        let line = match p {
            Progress::Steady {
                iteration,
                residual,
            } => format!("  iteration {iteration}  residual {residual:.3e}"),
            Progress::Transient { time, end_time, .. } => {
                format!("  t = {time:.6} / {end_time:.6} s")
            }
        };
        eprint!("\r{line:<60}");
    }

    fn finish(&mut self) {
        if self.enabled && self.last.is_some() {
            eprint!("\r{:<60}\r", "");
        }
    }
}

// ── solve ──────────────────────────────────────────────────────────────────

/// `name: backend` of every real fluid of the model, as the solve will
/// build it (`None` when the model has no real fluid).
fn real_fluid_backends(config: &NetworkConfig) -> Option<String> {
    let rows: Vec<String> = each_fluid_spec(config)
        .into_iter()
        .filter(|(_, spec)| spec.model == FluidModelKind::RealFluid)
        .map(|(named, spec)| {
            let fluid = spec
                .params
                .as_ref()
                .and_then(|p| p.get("fluidName"))
                .and_then(|v| v.as_text())
                .unwrap_or("?");
            let label = named.map_or(fluid.to_string(), |n| format!("{n} ({fluid})"));
            let backend = match PropertyBackend::from_params(spec.params.as_ref()) {
                Ok(b)
                    if spec
                        .params
                        .as_ref()
                        .is_some_and(|p| p.contains_key(PropertyBackend::PARAM)) =>
                {
                    b.as_str().to_string()
                }
                Ok(b) => format!("{} (default)", b.as_str()),
                Err(_) => "invalid".to_string(),
            };
            format!("{label}: {backend}")
        })
        .collect();
    (!rows.is_empty()).then(|| rows.join(", "))
}

/// One stderr line: how much of the solve the tables answered.
fn tabular_summary(d: &SolverDiagnostics) -> Option<String> {
    let t = &d.tabular;
    if t.is_empty() {
        return None;
    }
    let reasons: Vec<String> = t
        .fallback_reasons()
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| format!("{k} {n}"))
        .collect();
    Some(format!(
        "tabular backend: {} property updates, {} ({:.2} %) answered by HEOS{}",
        t.lookups(),
        t.fallbacks(),
        100.0 * t.fallbacks() as f64 / t.lookups() as f64,
        if reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", reasons.join(", "))
        }
    ))
}

fn cmd_solve(args: SolveArgs) -> Outcome {
    let (mut config, issues) = prepare(&args.model)?;
    if let Some(backend) = args.backend {
        set_real_fluid_backend(&mut config, backend.into());
    }
    if !issues.is_empty() {
        print_issues(&issues);
        return Ok(ExitStatus::InvalidInput);
    }
    if !args.quiet {
        for w in model_warnings(&config) {
            eprintln!("warning: {w}");
        }
        if let Some(w) = args
            .mode
            .and_then(|m| mode_override_warning(&config, m.into()))
        {
            eprintln!("warning: {w}");
        }
    }
    let cancel = CancelToken::new();
    install_ctrlc(&cancel);
    if !args.quiet {
        // Also the signal that Ctrl-C now cancels instead of killing the process.
        eprintln!(
            "solving \"{}\" ({})...",
            config.meta.name,
            mode_name(args.mode.map_or(config.settings.mode, Into::into))
        );
    }
    if !args.quiet
        && let Some(backends) = real_fluid_backends(&config)
    {
        eprintln!("property backend: {backends}");
    }
    let mut reporter = Reporter::new(args.quiet);
    let started = Instant::now();
    // The counters are per thread and the solve runs on this one.
    reset_solver_diagnostics();
    let solved = solve(
        &config,
        SolveOptions {
            mode: args.mode.map(Into::into),
            on_progress: Some(Box::new(|p| reporter.report(p))),
            cancel: Some(cancel.clone()),
        },
    );
    reporter.finish();
    let solution = match solved {
        Ok(s) => s,
        Err(SolveError::Validation(errors)) => {
            print_issues(&errors);
            return Ok(ExitStatus::InvalidInput);
        }
        Err(SolveError::Solver(e)) => return Err(Failure::failed(format!("solve failed: {e}"))),
    };

    let diagnostics = get_solver_diagnostics();
    let text = if args.json && args.diagnostics {
        let mut value = solution.to_value();
        value["diagnostics"] = serde_json::to_value(diagnostics).expect("diagnostics serialize");
        output::value_to_json(&value, args.compact)
    } else if args.json {
        output::to_json(&solution, args.compact)
    } else if args.csv {
        output::to_csv(&solution)
    } else {
        output::to_summary(&solution)
    };
    write_output(args.out.as_deref(), &text)?;

    if !args.quiet {
        eprintln!(
            "{} solve {} in {:.2} s",
            mode_name(solution.mode()),
            if solution.aborted() {
                "stopped early"
            } else if solution.converged() {
                "converged"
            } else {
                "did NOT converge"
            },
            started.elapsed().as_secs_f64()
        );
        if let Some(line) = tabular_summary(&diagnostics) {
            eprintln!("{line}");
        }
    }
    if args.diagnostics && !args.json {
        eprintln!(
            "diagnostics: {}",
            serde_json::to_string_pretty(&diagnostics).expect("diagnostics serialize")
        );
    }
    if cancel.is_cancelled() {
        eprintln!("interrupted");
        return Ok(ExitStatus::Interrupted);
    }
    Ok(if solution.converged() {
        ExitStatus::Ok
    } else {
        ExitStatus::NotConverged
    })
}

// ── validate ───────────────────────────────────────────────────────────────

fn cmd_validate(args: ValidateArgs) -> Outcome {
    let (config, issues) = prepare(&args.model)?;
    let warnings = model_warnings(&config);
    if args.json {
        let mut body = json!({ "valid": issues.is_empty(), "errors": issues });
        if !warnings.is_empty() {
            body["warnings"] = json!(warnings);
        }
        write_output(None, &format!("{body}\n"))?;
    } else if issues.is_empty() {
        println!(
            "ok: \"{}\" ({} nodes, {} branches, mode {})",
            config.meta.name,
            config.nodes.len(),
            config.branches.len(),
            mode_name(config.settings.mode)
        );
        for w in &warnings {
            eprintln!("warning: {w}");
        }
    } else {
        print_issues(&issues);
    }
    Ok(if issues.is_empty() {
        ExitStatus::Ok
    } else {
        ExitStatus::InvalidInput
    })
}

// ── convert ────────────────────────────────────────────────────────────────

fn cmd_convert(args: ConvertArgs) -> Outcome {
    let (text, path) = model::read_input(&args.input)?;
    let from = Format::detect(path, &text);
    let loaded = model::load_str(&text, from)?;
    let to = match (args.to, args.out.as_deref()) {
        (Some(t), _) => t.into(),
        (None, Some(out))
            if out
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json")) =>
        {
            Format::Json
        }
        (None, Some(out))
            if out
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("fn")) =>
        {
            Format::Fn
        }
        (None, _) => match from {
            Format::Fn => Format::Json,
            Format::Json => Format::Fn,
        },
    };
    if !loaded.issues.is_empty() {
        // Conversion is lossless, so a model that is still being built can be
        // converted; say so rather than refusing.
        eprintln!(
            "warning: the model has {} validation error(s) (convert is unaffected); run `openflume validate` to list them",
            loaded.issues.len()
        );
    }
    let out = match to {
        Format::Fn => model::to_fn(&loaded.config),
        Format::Json => model::to_json(&loaded.config),
    };
    write_output(args.out.as_deref(), &out)?;
    Ok(ExitStatus::Ok)
}

// ── examples ───────────────────────────────────────────────────────────────

fn render_example(info: &examples::ExampleInfo, format: FormatArg) -> Result<String, Failure> {
    match format {
        FormatArg::Fn => Ok(examples::source(info).to_string()),
        FormatArg::Json => Ok(model::to_json(&examples::load(info)?)),
    }
}

fn cmd_examples(cmd: ExamplesCmd) -> Outcome {
    match cmd {
        ExamplesCmd::List { json } => {
            if json {
                let body = serde_json::to_string_pretty(examples::list()).expect("serializes");
                write_output(None, &format!("{body}\n"))?;
            } else {
                let w = examples::list()
                    .iter()
                    .map(|e| e.slug.len())
                    .max()
                    .unwrap_or(0);
                for e in examples::list() {
                    println!("{:<w$}  {:<9}  {}", e.slug, e.mode, e.name);
                }
            }
            Ok(ExitStatus::Ok)
        }
        ExamplesCmd::Show { slug, format } => {
            let info = examples::find(&slug).ok_or_else(|| unknown_example(&slug))?;
            write_output(None, &render_example(info, format)?)?;
            Ok(ExitStatus::Ok)
        }
        ExamplesCmd::Write {
            slug,
            out,
            dir,
            format,
            force,
        } => {
            let info = examples::find(&slug).ok_or_else(|| unknown_example(&slug))?;
            let ext = if format == FormatArg::Json {
                "json"
            } else {
                "fn"
            };
            let path = out.unwrap_or_else(|| dir.join(format!("{}.{ext}", info.slug)));
            let text = render_example(info, format)?;
            let mut options = std::fs::OpenOptions::new();
            options.write(true);
            if force {
                options.create(true).truncate(true);
            } else {
                options.create_new(true);
            }
            let mut file = options.open(&path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Failure::invalid(format!(
                        "{} already exists (use --force to overwrite)",
                        path.display()
                    ))
                } else {
                    Failure::invalid(format!("{}: {e}", path.display()))
                }
            })?;
            file.write_all(text.as_bytes())
                .map_err(|e| Failure::invalid(format!("{}: {e}", path.display())))?;
            eprintln!("wrote {}", path.display());
            Ok(ExitStatus::Ok)
        }
    }
}

// ── fluids ─────────────────────────────────────────────────────────────────

fn cmd_fluids(cmd: FluidsCmd) -> Outcome {
    match cmd {
        FluidsCmd::List {
            incomp: true, json, ..
        } => {
            let entries = props::incomp_catalogue_json();
            if json {
                let body = serde_json::to_string_pretty(&entries).expect("serializes");
                write_output(None, &format!("{body}\n"))?;
            } else {
                let range = |lo: &Value, hi: &Value| match (lo.as_f64(), hi.as_f64()) {
                    (Some(lo), Some(hi)) => format!("{lo}–{hi}"),
                    _ => "—".to_string(),
                };
                println!(
                    "{:<12}  {:<6}  {:<17}  {:<9}  description",
                    "name", "basis", "T [K]", "x"
                );
                for e in &entries {
                    println!(
                        "{:<12}  {:<6}  {:<17}  {:<9}  {}",
                        e["name"].as_str().unwrap_or(""),
                        e["basis"].as_str().unwrap_or(""),
                        range(&e["tMin"], &e["tMax"]),
                        range(&e["xMin"], &e["xMax"]),
                        e["description"].as_str().unwrap_or("")
                    );
                }
            }
            Ok(ExitStatus::Ok)
        }
        FluidsCmd::List { curated, json, .. } => {
            let entries: Vec<Value> = props::catalogue_json()
                .into_iter()
                .filter(|e| !curated || e["curated"] == json!(true))
                .collect();
            if json {
                let body = serde_json::to_string_pretty(&entries).expect("serializes");
                write_output(None, &format!("{body}\n"))?;
            } else {
                let w = entries
                    .iter()
                    .filter_map(|e| e["name"].as_str())
                    .map(str::len)
                    .max()
                    .unwrap_or(0);
                for e in &entries {
                    let aliases: Vec<&str> = e["aliases"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    println!(
                        "{:<w$}  {:<14}  {}",
                        e["name"].as_str().unwrap_or(""),
                        e["cas"].as_str().unwrap_or(""),
                        aliases.join(", ")
                    );
                }
            }
            if !json {
                eprintln!(
                    "real fluids are evaluated by the \"{}\" backend unless fluid.params.backend (or `solve --backend`) says \"heos\"",
                    openflume_core::fluids::DEFAULT_REAL_FLUID_BACKEND.as_str()
                );
            }
            Ok(ExitStatus::Ok)
        }
        FluidsCmd::Props(args) => cmd_props(*args),
    }
}

fn unit_of(method: &str) -> &'static str {
    match method {
        "density" | "rhoSatLiquid" | "rhoSatVapor" => "kg/m3",
        "viscosity" => "Pa.s",
        "cp" | "cv" | "entropy" => "J/(kg.K)",
        "enthalpy" | "enthalpyPT" | "enthalpyPQ" | "internalEnergy" | "internalEnergyPH"
        | "hSatLiquid" | "hSatVapor" => "J/kg",
        "speedOfSound" => "m/s",
        "thermalConductivity" => "W/(m.K)",
        "temperatureFromEnthalpy"
        | "temperatureFromInternalEnergy"
        | "saturationTemperature"
        | "criticalTemperature" => "K",
        "criticalPressure" => "Pa",
        _ => "",
    }
}

fn cmd_props(args: PropsArgs) -> Outcome {
    if let Some(spec) = &args.mixture {
        return cmd_props_mixture(&args, spec);
    }
    let fluid: Arc<dyn FluidModel> = match (&args.name, &args.model) {
        (Some(name), None) if name.starts_with("INCOMP::") => {
            props::build_fluid(&props::incomp_spec(name))
        }
        (Some(name), None) => {
            let mut spec = props::real_fluid_spec(name);
            if let Some(b) = args.backend {
                spec.params.get_or_insert_with(Default::default).insert(
                    PropertyBackend::PARAM.to_string(),
                    openflume_core::schema::FluidParamValue::Text(
                        PropertyBackend::from(b).as_str().to_string(),
                    ),
                );
            }
            create_fluid_model(FluidModelKind::RealFluid, None, spec.params.as_ref())
        }
        (None, Some(model)) => {
            let params: Vec<(String, f64)> = args
                .params
                .iter()
                .map(|p| {
                    let (k, v) = p
                        .split_once('=')
                        .ok_or_else(|| Failure::invalid(format!("--param: expected KEY=NUMBER, got \"{p}\"")))?;
                    let v: f64 = v
                        .trim()
                        .parse()
                        .map_err(|_| Failure::invalid(format!("--param {k}: \"{v}\" is not a number")))?;
                    Ok((k.trim().to_string(), v))
                })
                .collect::<Result<_, Failure>>()?;
            let spec = props::analytic_spec(model, args.preset.as_deref(), &params)
                .map_err(|e| Failure::invalid(e.to_string()))?;
            props::build_fluid(&spec)
        }
        _ => {
            return Err(Failure::invalid(
                "give a fluid NAME (e.g. Nitrogen) or --model (incompressible, idealGas, expandableLiquid)",
            ));
        }
    }
    .map_err(|e| Failure::invalid(e.to_string()))?;

    let p = args.pressure;
    let state_inputs = [args.temperature, args.enthalpy, args.quality]
        .iter()
        .filter(|x| x.is_some())
        .count();
    if state_inputs > 1 {
        return Err(Failure::invalid("give at most one of -T, -H, -Q"));
    }
    let need_p = || p.ok_or_else(|| Failure::invalid("this state needs -P (pressure, Pa)"));

    // (method, args) in report order.
    let mut calls: Vec<(String, Vec<f64>)> = Vec::new();
    if !args.prop.is_empty() {
        for m in &args.prop {
            let inputs = props::inputs_of(m)
                .ok_or_else(|| Failure::invalid(PropError::UnknownMethod(m.clone()).to_string()))?;
            let call_args = match inputs {
                Inputs::None => vec![],
                Inputs::P => vec![need_p()?],
                Inputs::PT => vec![
                    need_p()?,
                    args.temperature
                        .ok_or_else(|| Failure::invalid(format!("{m} needs -T")))?,
                ],
                Inputs::PH => vec![
                    need_p()?,
                    args.enthalpy
                        .ok_or_else(|| Failure::invalid(format!("{m} needs -H")))?,
                ],
                Inputs::PU => {
                    return Err(Failure::invalid(format!(
                        "{m} takes an internal energy; use the Python API or `statePH`"
                    )));
                }
                Inputs::PQ => vec![
                    need_p()?,
                    args.quality
                        .ok_or_else(|| Failure::invalid(format!("{m} needs -Q")))?,
                ],
            };
            calls.push((m.clone(), call_args));
        }
    } else if let Some(t) = args.temperature {
        for m in [
            "density",
            "viscosity",
            "cp",
            "cv",
            "enthalpy",
            "internalEnergy",
            "entropy",
            "speedOfSound",
            "thermalConductivity",
        ] {
            calls.push((m.into(), vec![need_p()?, t]));
        }
    } else if let Some(h) = args.enthalpy {
        calls.push(("statePH".into(), vec![need_p()?, h]));
        calls.push(("internalEnergyPH".into(), vec![need_p()?, h]));
    } else if let Some(q) = args.quality {
        let pressure = need_p()?;
        let h = match props::evaluate(fluid.as_ref(), "enthalpyPQ", &[pressure, q]) {
            Ok(PropValue::Number(h)) => h,
            Ok(_) => unreachable!("enthalpyPQ is a number"),
            Err(e) => return Err(Failure::invalid(e.to_string())),
        };
        calls.push(("enthalpyPQ".into(), vec![pressure, q]));
        calls.push(("statePH".into(), vec![pressure, h]));
    } else if let Some(pressure) = p {
        for m in [
            "saturationTemperature",
            "hSatLiquid",
            "hSatVapor",
            "rhoSatLiquid",
            "rhoSatVapor",
        ] {
            calls.push((m.into(), vec![pressure]));
        }
    } else {
        for m in ["criticalPressure", "criticalTemperature"] {
            calls.push((m.into(), vec![]));
        }
    }

    // One flat list of (name, unit, value-or-reason).
    let mut rows: Vec<(String, &'static str, Result<Value, String>)> = Vec::new();
    if args.name.is_some() {
        rows.push((
            "backend".into(),
            "",
            Ok(Value::String(fluid.metadata().backend.as_str().into())),
        ));
    }
    for (method, call_args) in &calls {
        match props::evaluate(fluid.as_ref(), method, call_args) {
            Ok(PropValue::State(s)) => {
                let obj = PropValue::State(s).to_json();
                for (key, unit) in [
                    ("T", "K"),
                    ("rho", "kg/m3"),
                    ("quality", ""),
                    ("mu", "Pa.s"),
                    ("k", "W/(m.K)"),
                    ("cp", "J/(kg.K)"),
                    ("phase", ""),
                ] {
                    rows.push((format!("state.{key}"), unit, Ok(obj[key].clone())));
                }
            }
            Ok(v) => rows.push((method.clone(), unit_of(method), Ok(v.to_json()))),
            Err(e) => rows.push((method.clone(), unit_of(method), Err(e.to_string()))),
        }
    }

    print_prop_rows(&rows, args.json)?;
    let any_failed = rows.iter().any(|(_, _, v)| v.is_err());
    // Properties a model does not define are normal in the default listing;
    // only an explicit --prop request that fails is an error.
    Ok(if any_failed && !args.prop.is_empty() {
        ExitStatus::InvalidInput
    } else {
        ExitStatus::Ok
    })
}

/// One property row: name, unit, and the value or why it is unavailable.
type PropRow = (String, &'static str, Result<Value, String>);

/// Print property rows as a flat JSON object (unavailable values `null`) or
/// as an aligned listing (unavailable values `n/a (reason)`).
fn print_prop_rows(rows: &[PropRow], json: bool) -> Result<(), Failure> {
    if json {
        let mut obj = serde_json::Map::new();
        for (name, _, v) in rows {
            obj.insert(
                name.clone(),
                match v {
                    Ok(v) => v.clone(),
                    Err(_) => Value::Null,
                },
            );
        }
        let body = serde_json::to_string_pretty(&Value::Object(obj)).expect("serializes");
        write_output(None, &format!("{body}\n"))?;
    } else {
        let w = rows.iter().map(|(n, _, _)| n.len()).max().unwrap_or(0);
        for (name, unit, v) in rows {
            let shown = match v {
                Ok(Value::Number(n)) => format!("{:.9e}", n.as_f64().unwrap_or(f64::NAN)),
                Ok(Value::Null) => "—".to_string(),
                Ok(Value::String(s)) => s.clone(),
                Ok(other) => other.to_string(),
                Err(reason) => format!("n/a ({reason})"),
            };
            println!("{name:<w$}  {shown}  {unit}");
        }
    }
    Ok(())
}

/// `fluids props --mixture`: a Dalton mixture of HEOS components at
/// (P, T), (P, h) or (partial pressures, T).
fn cmd_props_mixture(args: &PropsArgs, spec: &str) -> Outcome {
    let invalid = |e: props::MixtureArgError| Failure::invalid(e.to_string());
    if matches!(args.backend, Some(BackendArg::Tabular)) {
        return Err(invalid(props::MixtureArgError::TabularBackend));
    }
    let basis = if args.partial_pressures {
        props::MixtureBasis::PartialPressures
    } else if args.mole_fractions {
        props::MixtureBasis::MoleFractions
    } else {
        props::MixtureBasis::MassFractions
    };
    let input = match (basis, args.pressure, args.temperature, args.enthalpy) {
        (props::MixtureBasis::PartialPressures, None, Some(t), None) => {
            props::MixtureInput::T { t }
        }
        (props::MixtureBasis::PartialPressures, ..) => {
            return Err(invalid(props::MixtureArgError::PartialPressureInput {
                basis,
            }));
        }
        (_, Some(p), Some(t), None) => props::MixtureInput::PT { p, t },
        (_, Some(p), None, Some(h)) => props::MixtureInput::PH { p, h },
        _ => return Err(invalid(props::MixtureArgError::FractionInput { basis })),
    };
    let components = props::parse_mixture(spec).map_err(invalid)?;
    let eval = props::evaluate_mixture(&components, basis, input).map_err(invalid)?;
    let names = eval.mixture.component_names();
    let st = &eval.state;
    let lacking = |missing: &dyn Fn(&openflume_core::fluids::ComponentState) -> bool| {
        names
            .iter()
            .zip(&st.components)
            .filter(|(_, c)| c.as_ref().is_some_and(missing))
            .map(|(n, _)| *n)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let no_mu = lacking(&|c| c.mu.is_none());
    let no_k = lacking(&|c| c.k.is_none());
    let num = |x: f64| Ok(json!(x));
    let undefined = |x: Option<f64>| x.map(|v| json!(v)).ok_or("undefined at this state".into());
    let mu = eval
        .transport
        .mu
        .map(|v| json!(v))
        .ok_or_else(|| format!("no viscosity model for {no_mu}"));
    let k = eval.transport.k.map(|v| json!(v)).ok_or_else(|| {
        if no_k.is_empty() {
            format!("needs the viscosity of every component; no viscosity model for {no_mu}")
        } else {
            format!("no conductivity model for {no_k}")
        }
    });
    let mut rows: Vec<PropRow> = vec![
        (
            "backend".into(),
            "",
            Ok(Value::String(PropertyBackend::Heos.as_str().into())),
        ),
        ("pressure".into(), "Pa", num(st.p)),
        ("temperature".into(), "K", num(st.t)),
        ("density".into(), "kg/m3", num(st.rho)),
        ("viscosity".into(), "Pa.s", mu),
        ("cp".into(), "J/(kg.K)", undefined(st.cp)),
        ("cv".into(), "J/(kg.K)", num(st.cv)),
        ("enthalpy".into(), "J/kg", num(st.h)),
        ("internalEnergy".into(), "J/kg", num(st.u)),
        ("entropy".into(), "J/(kg.K)", num(st.s)),
        ("speedOfSound".into(), "m/s", undefined(st.sound_speed)),
        ("thermalConductivity".into(), "W/(m.K)", k),
        (
            "phase".into(),
            "",
            Ok(Value::String(st.phase().as_str().into())),
        ),
    ];
    let pk = st.partial_pressures();
    let condensate = st.condensate_fractions();
    for (i, name) in names.iter().enumerate() {
        rows.push((
            format!("{name}.massFraction"),
            "",
            num(st.mass_fractions[i]),
        ));
        rows.push((
            format!("{name}.moleFraction"),
            "",
            num(st.mole_fractions[i]),
        ));
        rows.push((format!("{name}.partialPressure"), "Pa", num(pk[i])));
        rows.push((
            format!("{name}.condensateFraction"),
            "",
            Ok(condensate[i].map_or(Value::Null, |c| json!(c))),
        ));
    }
    print_prop_rows(&rows, args.json)?;
    Ok(ExitStatus::Ok)
}

// ── sweep ──────────────────────────────────────────────────────────────────

fn cmd_sweep(args: SweepArgs) -> Outcome {
    let (config, issues) = prepare(&args.model)?;
    if !issues.is_empty() {
        print_issues(&issues);
        return Ok(ExitStatus::InvalidInput);
    }
    let mut spec = match &args.spec {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| Failure::invalid(format!("{}: {e}", path.display())))?;
            SweepSpec::from_json_str(&text).map_err(|e| Failure::invalid(e.to_string()))?
        }
        None => SweepSpec::default(),
    };
    for p in &args.params {
        spec.parameters
            .push(SweepParam::parse_cli(p).map_err(|e| Failure::invalid(e.to_string()))?);
    }
    if args.zip {
        spec.combine = Combine::Zip;
    }
    if let Some(m) = args.mode {
        spec.mode = Some(m.into());
    }
    if !args.outputs.is_empty() {
        spec.outputs = args.outputs.clone();
    }
    if !args.quiet
        && let Some(w) = spec.mode.and_then(|m| mode_override_warning(&config, m))
    {
        eprintln!("warning: {w}");
    }

    let cancel = CancelToken::new();
    install_ctrlc(&cancel);
    let show = !args.quiet && std::io::stderr().is_terminal();
    let progress = |done: usize, total: usize| {
        if show {
            eprint!("\r  {done}/{total} cases");
        }
    };
    let outcome = run_sweep(
        &config,
        &spec,
        &SweepOptions {
            threads: args.threads,
            keep_solutions: args.keep_results,
            cancel: Some(cancel.clone()),
            on_case: Some(&progress),
        },
    )
    .map_err(|e| Failure::invalid(e.to_string()))?;
    if show {
        eprintln!();
    }

    let text = if args.json {
        let mut s =
            serde_json::to_string_pretty(&outcome.to_json(args.keep_results)).expect("serializes");
        s.push('\n');
        s
    } else {
        outcome.to_csv()
    };
    write_output(args.out.as_deref(), &text)?;

    let converged = outcome
        .rows
        .iter()
        .filter(|r| r.status == openflume_cli::sweep::CaseStatus::Converged)
        .count();
    if !args.quiet {
        eprintln!("{converged}/{} cases converged", outcome.rows.len());
        for r in outcome.rows.iter().filter(|r| r.message.is_some()) {
            eprintln!(
                "  case {} ({}): {}",
                r.index,
                r.status.as_str(),
                r.message.as_deref().unwrap_or("")
            );
        }
    }
    if cancel.is_cancelled() {
        eprintln!("interrupted");
        return Ok(ExitStatus::Interrupted);
    }
    Ok(if outcome.all_converged() {
        ExitStatus::Ok
    } else if outcome.any_invalid() {
        ExitStatus::InvalidInput
    } else {
        ExitStatus::NotConverged
    })
}

// ── serve ──────────────────────────────────────────────────────────────────

fn cmd_serve(args: ServeArgs) -> Outcome {
    let cwd = std::env::current_dir()
        .map_err(|e| Failure::invalid(format!("cannot read the current directory: {e}")))?;
    let mut config = ServerConfig::new(
        args.dir.unwrap_or_else(|| serve::default_dist_dir(&cwd)),
        args.library
            .unwrap_or_else(|| serve::default_library_dir(&cwd)),
    );
    config.host = args.host.trim().to_string();
    if config.host.is_empty() {
        config.host = serve::DEFAULT_HOST.to_string();
    }
    config.port = args.port;
    config.allow_remote_writes = args.allow_remote_writes;
    let dist_dir = config.dist_dir.clone();
    let library_dir = config.library_dir.clone();
    let host = config.host.clone();
    let loopback = serve::is_loopback_host(&host);
    let writes = config.writes_enabled();
    let remote_writes = config.allow_remote_writes;

    if !dist_dir.join("index.html").exists() {
        eprintln!(
            "[serve] warning: {} does not exist — build the web app first \
             (`cd crates/app && trunk build --release`, see crates/app/README.md) \
             or pass --dir.",
            dist_dir.join("index.html").display()
        );
    }
    let server = Server::bind(config)
        .map_err(|e| Failure::invalid(format!("cannot listen on {host}: {e}")))?;
    let addr = server
        .local_addr()
        .map_err(|e| Failure::invalid(e.to_string()))?;
    let shown_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.clone()
    };
    let base = format!("http://{shown_host}:{}", addr.port());
    println!("[serve] OpenFLUME app:  {base}/");
    println!("[serve] static root:    {}", dist_dir.display());
    println!("[serve] library root:   {}", library_dir.display());
    println!("[serve] discovery API:  {base}/api/library");
    if writes {
        println!("[serve] creation API:   POST {base}/api/library/components");
    } else {
        println!(
            "[serve] creation API:   DISABLED (non-loopback bind; restart with \
             --allow-remote-writes to enable it)"
        );
    }
    if !loopback && remote_writes {
        eprintln!(
            "[serve] warning: component creation is ENABLED on a non-loopback interface — \
             anyone who can reach this port can add components to your library."
        );
    }
    let handle = server
        .handle()
        .map_err(|e| Failure::invalid(e.to_string()))?;
    let _ = ctrlc::set_handler(move || handle.shutdown());
    server
        .run()
        .map_err(|e| Failure::failed(format!("server error: {e}")))?;
    Ok(ExitStatus::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(arg: &OsStr) -> ModelSource {
        ModelSourceParser
            .parse_ref(&clap::Command::new("t"), None, arg)
            .expect("any argument is a model source")
    }

    #[test]
    fn the_model_argument_is_stdin_an_example_or_a_path() {
        assert!(matches!(source(OsStr::new("-")), ModelSource::Stdin));
        assert!(matches!(
            source(OsStr::new("example:tank-blowdown")),
            ModelSource::Example(slug) if slug == "tank-blowdown"
        ));
        assert!(matches!(
            source(OsStr::new("models/a.fn")),
            ModelSource::Path(p) if p == Path::new("models/a.fn")
        ));
        // `example:` is only a prefix of the whole argument.
        assert!(matches!(
            source(OsStr::new("./example:x.fn")),
            ModelSource::Path(_)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_model_path_need_not_be_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let name = OsStr::from_bytes(b"caf\xe9.fn");
        assert!(matches!(source(name), ModelSource::Path(p) if p.as_os_str() == name));
    }

    #[test]
    fn exit_statuses_keep_the_documented_codes() {
        let codes = [
            ExitStatus::Ok,
            ExitStatus::NotConverged,
            ExitStatus::InvalidInput,
            ExitStatus::Interrupted,
        ]
        .map(ExitStatus::code);
        assert_eq!(codes, [0, 1, 2, 130]);
    }
}
