//! Parameter sweeps: solve one model over a set of parameter values, in
//! parallel on std threads.
//!
//! # Spec
//!
//! A sweep is a list of parameters, each a path into the model (see
//! [`assign`](crate::assign)) with the values it takes, plus how they combine:
//!
//! ```json
//! {
//!   "parameters": [
//!     { "path": "branches[o].component.cd", "values": [0.55, 0.60, 0.65] },
//!     { "path": "nodes[in].pressure", "range": { "start": 1e5, "stop": 4e5, "num": 4 } }
//!   ],
//!   "combine": "product",
//!   "mode": "steady",
//!   "outputs": ["branches.o.mdot", "nodes.tank.pressure:max"]
//! }
//! ```
//!
//! * `values` is an explicit list; `range` is `num` points from `start` to
//!   `stop` inclusive, `"scale": "linear"` (default) or `"log"` (geometric,
//!   both ends positive).
//! * `combine` is `"product"` (default; every combination, the first
//!   parameter varying slowest) or `"zip"` (the i-th value of each, equal
//!   lengths required).
//! * `mode` overrides `settings.mode`.
//! * `outputs` are `table.id.quantity[:reduce]` selectors into the result
//!   (`table` is `nodes`, `branches`, `solidNodes`, `conductors` or
//!   `junctions`; the id may contain dots). A transient history is reduced
//!   with `final` (default), `first`, `min`, `max` or `mean`. Without
//!   `outputs`, every node `pressure` and branch `mdot` is reported.
//!
//! Each case is the base model with that case's values applied, validated and
//! solved independently, so a case that is invalid or fails does not stop the
//! others; it is reported in its row.

use openflume_core::math::DetMath;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use openflume_core::schema::{NetworkConfig, SolveMode};
use openflume_core::solver::CancelToken;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::assign::{AssignError, Assignment, apply_to_config, parse_value};
use crate::error::SolveError;
use crate::output::{csv_cell, csv_field};
use crate::run::{Solution, SolveOptions, mode_name, parse_mode, solve};

/// Upper bound on the number of cases one sweep may expand to.
pub const MAX_CASES: usize = 1_000_000;

/// Why a sweep spec, parameter or output selector was refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SweepError {
    #[error("range: num must be at least 1")]
    RangeNumZero,
    #[error("range: start and stop must be finite")]
    RangeNotFinite,
    #[error("range: a log range needs positive start and stop")]
    LogRangeNotPositive,
    #[error("the sweep exceeds {MAX_CASES} cases")]
    TooManyCases,
    /// A `--param` without `=`.
    #[error("expected PATH=VALUES, got \"{0}\"")]
    ExpectedPathValues(String),
    /// A malformed `lin:` / `log:` range; `prefix` includes the colon.
    #[error("expected {prefix}START:STOP:N, got \"{got}\"")]
    BadRangeForm { prefix: &'static str, got: String },
    #[error("{path}: give exactly one of \"values\" or \"range\"")]
    ValuesOrRange { path: String },
    #[error("{path}: no values")]
    NoValues { path: String },
    #[error("a sweep needs at least one parameter")]
    NoParameters,
    #[error("zip needs every parameter to have the same number of values")]
    ZipLengthMismatch,
    /// The JSON spec did not deserialise (the serde message).
    #[error("invalid sweep spec: {0}")]
    InvalidSpec(String),
    /// A parameter path that does not parse (see [`assign`](crate::assign)).
    #[error("{path}: {source}")]
    InvalidPath { path: String, source: AssignError },
    #[error(
        "output \"{selector}\": unknown reduction \"{reduction}\" (final, first, min, max, mean)"
    )]
    UnknownReduction { selector: String, reduction: String },
    #[error("output \"{0}\": expected table.id.quantity")]
    BadSelector(String),
    #[error("output \"{0}\": table must be one of {names}", names = Table::NAMES)]
    BadSelectorTable(String),
    #[error("could not start a sweep worker thread: {0}")]
    WorkerSpawn(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Combine {
    #[default]
    Product,
    Zip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scale {
    #[default]
    Linear,
    Log,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub start: f64,
    pub stop: f64,
    pub num: usize,
    #[serde(default)]
    pub scale: Scale,
}

impl Range {
    pub fn points(&self) -> Result<Vec<f64>, SweepError> {
        if self.num == 0 {
            return Err(SweepError::RangeNumZero);
        }
        // Before the allocation below: `num` comes straight from the user.
        if self.num > MAX_CASES {
            return Err(SweepError::TooManyCases);
        }
        if !self.start.is_finite() || !self.stop.is_finite() {
            return Err(SweepError::RangeNotFinite);
        }
        if self.scale == Scale::Log && !(self.start > 0.0 && self.stop > 0.0) {
            return Err(SweepError::LogRangeNotPositive);
        }
        if self.num == 1 {
            return Ok(vec![self.start]);
        }
        let n = (self.num - 1) as f64;
        Ok((0..self.num)
            .map(|i| {
                let f = i as f64 / n;
                // Pin the end exactly: start + f·(stop − start) can miss it by an ulp.
                if i == self.num - 1 {
                    self.stop
                } else {
                    match self.scale {
                        Scale::Linear => self.start + f * (self.stop - self.start),
                        Scale::Log => {
                            (self.start.dln() + f * (self.stop.dln() - self.start.dln())).dexp()
                        }
                    }
                }
            })
            .collect())
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepParam {
    pub path: String,
    #[serde(default)]
    pub values: Option<Vec<Value>>,
    #[serde(default)]
    pub range: Option<Range>,
}

impl SweepParam {
    /// An explicit list.
    pub fn list(path: impl Into<String>, values: Vec<Value>) -> Self {
        SweepParam {
            path: path.into(),
            values: Some(values),
            range: None,
        }
    }

    /// Parse the command-line form `PATH=v1,v2,...` or
    /// `PATH=lin:START:STOP:N` / `PATH=log:START:STOP:N`.
    pub fn parse_cli(text: &str) -> Result<SweepParam, SweepError> {
        let (path, rhs) = text
            .split_once('=')
            .ok_or_else(|| SweepError::ExpectedPathValues(text.to_string()))?;
        for (prefix, scale) in [("lin:", Scale::Linear), ("log:", Scale::Log)] {
            if let Some(spec) = rhs.strip_prefix(prefix) {
                let parts: Vec<&str> = spec.split(':').collect();
                let bad = || SweepError::BadRangeForm {
                    prefix,
                    got: rhs.to_string(),
                };
                if parts.len() != 3 {
                    return Err(bad());
                }
                return Ok(SweepParam {
                    path: path.trim().to_string(),
                    values: None,
                    range: Some(Range {
                        start: parts[0].trim().parse().map_err(|_| bad())?,
                        stop: parts[1].trim().parse().map_err(|_| bad())?,
                        num: parts[2].trim().parse().map_err(|_| bad())?,
                        scale,
                    }),
                });
            }
        }
        Ok(SweepParam::list(
            path.trim(),
            rhs.split(',').map(parse_value).collect(),
        ))
    }

    /// The values this parameter takes.
    pub fn expand(&self) -> Result<Vec<Value>, SweepError> {
        let values = match (&self.values, &self.range) {
            (Some(v), None) => v.clone(),
            (None, Some(r)) => r.points()?.into_iter().map(|x| json!(x)).collect(),
            _ => {
                return Err(SweepError::ValuesOrRange {
                    path: self.path.clone(),
                });
            }
        };
        if values.is_empty() {
            return Err(SweepError::NoValues {
                path: self.path.clone(),
            });
        }
        Ok(values)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepSpec {
    pub parameters: Vec<SweepParam>,
    #[serde(default)]
    pub combine: Combine,
    /// `"steady"` / `"transient"`; overrides `settings.mode`.
    #[serde(default, deserialize_with = "deserialize_mode")]
    pub mode: Option<SolveMode>,
    #[serde(default)]
    pub outputs: Vec<String>,
}

/// `"steady"` / `"transient"`, refused with the same words everywhere a solve
/// mode is named (`parse_mode`).
fn deserialize_mode<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SolveMode>, D::Error> {
    let Some(name) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    parse_mode(&name)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom(format!("unknown solve mode \"{name}\"")))
}

impl SweepSpec {
    pub fn from_json_str(text: &str) -> Result<SweepSpec, SweepError> {
        serde_json::from_str(text).map_err(|e| SweepError::InvalidSpec(e.to_string()))
    }

    pub fn from_value(value: Value) -> Result<SweepSpec, SweepError> {
        serde_json::from_value(value).map_err(|e| SweepError::InvalidSpec(e.to_string()))
    }

    /// Every case's parameter values, in run order.
    pub fn cases(&self) -> Result<Vec<Vec<Value>>, SweepError> {
        if self.parameters.is_empty() {
            return Err(SweepError::NoParameters);
        }
        // The cap is applied axis by axis, so an oversized sweep is refused
        // before the remaining axes are expanded.
        let mut axes: Vec<Vec<Value>> = Vec::with_capacity(self.parameters.len());
        let mut total: usize = 1;
        for param in &self.parameters {
            let axis = param.expand()?;
            total = match self.combine {
                Combine::Product => total.checked_mul(axis.len()),
                Combine::Zip => Some(axis.len()),
            }
            .filter(|t| *t <= MAX_CASES)
            .ok_or(SweepError::TooManyCases)?;
            axes.push(axis);
        }
        match self.combine {
            Combine::Zip => {
                let n = axes[0].len();
                if axes.iter().any(|a| a.len() != n) {
                    return Err(SweepError::ZipLengthMismatch);
                }
                Ok((0..n)
                    .map(|i| axes.iter().map(|a| a[i].clone()).collect())
                    .collect())
            }
            Combine::Product => {
                let mut cases = Vec::with_capacity(total);
                for index in 0..total {
                    // First parameter slowest.
                    let mut rem = index;
                    let mut case = vec![Value::Null; axes.len()];
                    for (k, axis) in axes.iter().enumerate().rev() {
                        case[k] = axis[rem % axis.len()].clone();
                        rem /= axis.len();
                    }
                    cases.push(case);
                }
                Ok(cases)
            }
        }
    }
}

/// How a transient history collapses to one number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reduce {
    Final,
    First,
    Min,
    Max,
    Mean,
}

/// A parsed output selector.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Selector {
    table: Table,
    id: String,
    quantity: String,
    reduce: Reduce,
}

/// The result table a selector reads from (the keys of the result JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Table {
    Nodes,
    Branches,
    SolidNodes,
    Conductors,
    Junctions,
}

impl Table {
    /// For the error message: every name [`Table::parse`] accepts.
    const NAMES: &'static str = "nodes, branches, solidNodes, conductors, junctions";

    fn parse(name: &str) -> Option<Table> {
        match name {
            "nodes" => Some(Table::Nodes),
            "branches" => Some(Table::Branches),
            "solidNodes" => Some(Table::SolidNodes),
            "conductors" => Some(Table::Conductors),
            "junctions" => Some(Table::Junctions),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Table::Nodes => "nodes",
            Table::Branches => "branches",
            Table::SolidNodes => "solidNodes",
            Table::Conductors => "conductors",
            Table::Junctions => "junctions",
        }
    }
}

impl Selector {
    fn parse(text: &str) -> Result<Selector, SweepError> {
        let (body, reduce) = match text.rsplit_once(':') {
            Some((body, r)) => (
                body,
                match r {
                    "final" => Reduce::Final,
                    "first" => Reduce::First,
                    "min" => Reduce::Min,
                    "max" => Reduce::Max,
                    "mean" => Reduce::Mean,
                    other => {
                        return Err(SweepError::UnknownReduction {
                            selector: text.to_string(),
                            reduction: other.to_string(),
                        });
                    }
                },
            ),
            None => (text, Reduce::Final),
        };
        let bad = || SweepError::BadSelector(text.to_string());
        let (table, rest) = body.split_once('.').ok_or_else(bad)?;
        let (id, quantity) = rest.rsplit_once('.').ok_or_else(bad)?;
        let table = Table::parse(table).filter(|_| !id.is_empty() && !quantity.is_empty());
        let Some(table) = table else {
            return Err(SweepError::BadSelectorTable(text.to_string()));
        };
        Ok(Selector {
            table,
            id: id.into(),
            quantity: quantity.into(),
            reduce,
        })
    }

    fn pick(&self, result: &Value) -> Option<f64> {
        let v = result
            .get(self.table.key())?
            .get(&self.id)?
            .get(&self.quantity)?;
        let series: Vec<f64> = match v {
            Value::Number(n) => return n.as_f64().filter(|x| x.is_finite()),
            // A null is a non-finite number in the result.
            Value::Array(items) => items
                .iter()
                .map(|x| x.as_f64().unwrap_or(f64::NAN))
                .collect(),
            _ => return None,
        };
        let finite = series.iter().copied().filter(|x| x.is_finite());
        match self.reduce {
            Reduce::Final => series.last().copied().filter(|x| x.is_finite()),
            Reduce::First => series.first().copied().filter(|x| x.is_finite()),
            Reduce::Min => finite.reduce(f64::min),
            Reduce::Max => finite.reduce(f64::max),
            Reduce::Mean => {
                let (sum, n) = finite.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
                (n > 0).then_some(sum / n as f64)
            }
        }
    }
}

/// Outcome of one case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseStatus {
    Converged,
    NotConverged,
    /// Cancelled or ended by a stop rule before finishing.
    Aborted,
    /// The patched model did not decode or failed validation.
    Invalid,
    /// The solver returned an error (or hit an internal failure).
    Failed,
}

impl CaseStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            CaseStatus::Converged => "converged",
            CaseStatus::NotConverged => "not-converged",
            CaseStatus::Aborted => "aborted",
            CaseStatus::Invalid => "invalid",
            CaseStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SweepRow {
    pub index: usize,
    /// The parameter values of this case, in spec order.
    pub params: Vec<Value>,
    pub status: CaseStatus,
    /// Why the case is `invalid` or `failed`.
    pub message: Option<String>,
    /// Steady: outer iterations. Transient: accepted steps.
    pub iterations: Option<u64>,
    /// Steady only.
    pub residual: Option<f64>,
    /// One per selected output; `None` when absent or non-finite.
    pub outputs: Vec<Option<f64>>,
    pub seconds: f64,
    /// The full result, when [`SweepOptions::keep_solutions`] is set.
    pub solution: Option<Solution>,
}

#[derive(Debug, Clone)]
pub struct SweepOutcome {
    /// Parameter paths, in spec order.
    pub parameters: Vec<String>,
    /// Output selectors, in column order.
    pub outputs: Vec<String>,
    pub rows: Vec<SweepRow>,
}

impl SweepOutcome {
    /// True when every case converged.
    #[must_use]
    pub fn all_converged(&self) -> bool {
        self.rows.iter().all(|r| r.status == CaseStatus::Converged)
    }

    /// True when any case's input was invalid.
    #[must_use]
    pub fn any_invalid(&self) -> bool {
        self.rows.iter().any(|r| r.status == CaseStatus::Invalid)
    }

    pub fn to_csv(&self) -> String {
        let mut header: Vec<String> = self.parameters.iter().map(|p| csv_field(p)).collect();
        header.extend(["status", "iterations", "residual", "seconds"].map(String::from));
        header.extend(self.outputs.iter().map(|o| csv_field(o)));
        let mut out = header.join(",");
        out.push('\n');
        for row in &self.rows {
            let mut cells: Vec<String> = row.params.iter().map(csv_cell).collect();
            cells.push(row.status.as_str().into());
            cells.push(row.iterations.map(|n| n.to_string()).unwrap_or_default());
            cells.push(row.residual.map(|r| r.to_string()).unwrap_or_default());
            cells.push(format!("{:.4}", row.seconds));
            cells.extend(
                row.outputs
                    .iter()
                    .map(|o| o.map(|x| x.to_string()).unwrap_or_else(|| "nan".into())),
            );
            out.push_str(&cells.join(","));
            out.push('\n');
        }
        out
    }

    /// The table as JSON. With `include_results`, each row carries the full
    /// result of its case (when it was kept).
    #[must_use]
    pub fn to_json(&self, include_results: bool) -> Value {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|r| {
                let mut params = serde_json::Map::new();
                for (name, v) in self.parameters.iter().zip(&r.params) {
                    params.insert(name.clone(), v.clone());
                }
                let mut outputs = serde_json::Map::new();
                for (name, v) in self.outputs.iter().zip(&r.outputs) {
                    outputs.insert(name.clone(), v.map_or(Value::Null, |x| json!(x)));
                }
                let mut row = json!({
                    "index": r.index,
                    "params": params,
                    "status": r.status.as_str(),
                    "outputs": outputs,
                    "seconds": r.seconds,
                });
                let obj = row.as_object_mut().expect("object");
                if let Some(m) = &r.message {
                    obj.insert("message".into(), json!(m));
                }
                if let Some(n) = r.iterations {
                    obj.insert("iterations".into(), json!(n));
                }
                if let Some(x) = r.residual {
                    obj.insert("residual".into(), json!(x));
                }
                if let Some(s) = r.solution.as_ref().filter(|_| include_results) {
                    obj.insert("result".into(), s.to_value());
                }
                row
            })
            .collect();
        json!({
            "parameters": self.parameters,
            "outputs": self.outputs,
            "cases": rows.len(),
            "converged": self.rows.iter().filter(|r| r.status == CaseStatus::Converged).count(),
            "rows": rows,
        })
    }
}

/// Run-time options of [`run_sweep`].
#[derive(Default)]
pub struct SweepOptions<'a> {
    /// Worker threads; default: the available parallelism.
    pub threads: Option<usize>,
    /// Keep every case's full result (memory grows with the case count).
    pub keep_solutions: bool,
    /// Cancels every running and pending case.
    pub cancel: Option<CancelToken>,
    /// Called after each case with `(done, total)`, from a worker thread.
    pub on_case: Option<&'a (dyn Fn(usize, usize) + Sync)>,
}

/// Default outputs: every node pressure and branch mass flow.
fn default_outputs(config: &NetworkConfig) -> Vec<String> {
    config
        .nodes
        .iter()
        .map(|n| format!("nodes.{}.pressure", n.id))
        .chain(
            config
                .branches
                .iter()
                .map(|b| format!("branches.{}.mdot", b.id)),
        )
        .collect()
}

const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Run every case of `spec` over `base`.
///
/// Returns an error only for a malformed spec; per-case problems are in the
/// rows. Rows are in case order whatever the thread count.
pub fn run_sweep(
    base: &NetworkConfig,
    spec: &SweepSpec,
    options: &SweepOptions<'_>,
) -> Result<SweepOutcome, SweepError> {
    let cases = spec.cases()?;
    let mode = spec.mode;
    let outputs: Vec<String> = if spec.outputs.is_empty() {
        default_outputs(base)
    } else {
        spec.outputs.clone()
    };
    let selectors: Vec<Selector> = outputs
        .iter()
        .map(|o| Selector::parse(o))
        .collect::<Result<_, _>>()?;
    for p in &spec.parameters {
        crate::assign::parse_path(p.path.trim()).map_err(|source| SweepError::InvalidPath {
            path: p.path.clone(),
            source,
        })?;
    }

    let total = cases.len();
    let threads = options
        .threads
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
        .clamp(1, total);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let rows: Mutex<Vec<Option<SweepRow>>> = Mutex::new(vec![None; total]);

    let work = || {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= total {
                break;
            }
            let row = run_case(base, spec, mode, &selectors, i, &cases[i], options);
            rows.lock().expect("sweep rows lock")[i] = Some(row);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(cb) = options.on_case {
                cb(n, total);
            }
        }
    };
    // The workers pull cases from a shared counter, so fewer threads than
    // asked for still finish every case; only having none is an error.
    std::thread::scope(|scope| {
        let mut started = 0;
        let mut spawn_failure = None;
        for k in 0..threads {
            let spawned = std::thread::Builder::new()
                .name(format!("openflume-sweep-{k}"))
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(scope, work);
            match spawned {
                Ok(_) => started += 1,
                Err(e) => {
                    spawn_failure = Some(e);
                    break;
                }
            }
        }
        match spawn_failure {
            Some(e) if started == 0 => Err(SweepError::WorkerSpawn(e.to_string())),
            _ => Ok(()),
        }
    })?;

    let rows = rows
        .into_inner()
        .expect("sweep rows lock")
        .into_iter()
        .map(|r| r.expect("every case ran"))
        .collect();
    Ok(SweepOutcome {
        parameters: spec.parameters.iter().map(|p| p.path.clone()).collect(),
        outputs,
        rows,
    })
}

fn run_case(
    base: &NetworkConfig,
    spec: &SweepSpec,
    mode: Option<SolveMode>,
    selectors: &[Selector],
    index: usize,
    values: &[Value],
    options: &SweepOptions<'_>,
) -> SweepRow {
    let started = Instant::now();
    let mut row = SweepRow {
        index,
        params: values.to_vec(),
        status: CaseStatus::Failed,
        message: None,
        iterations: None,
        residual: None,
        outputs: vec![None; selectors.len()],
        seconds: 0.0,
        solution: None,
    };
    let finish = |mut row: SweepRow| {
        row.seconds = started.elapsed().as_secs_f64();
        row
    };
    if options
        .cancel
        .as_ref()
        .is_some_and(CancelToken::is_cancelled)
    {
        row.status = CaseStatus::Aborted;
        return finish(row);
    }
    let assignments: Result<Vec<Assignment>, _> = spec
        .parameters
        .iter()
        .zip(values)
        .map(|(p, v)| Assignment::new(&p.path, v.clone()))
        .collect();
    let patched = assignments
        .map_err(|e| e.to_string())
        .and_then(|a| apply_to_config(base, &a).map_err(|e| e.to_string()));
    let config = match patched {
        Ok(c) => c,
        Err(message) => {
            row.status = CaseStatus::Invalid;
            row.message = Some(message);
            return finish(row);
        }
    };
    let solved = catch_unwind(AssertUnwindSafe(|| {
        solve(
            &config,
            SolveOptions {
                mode,
                on_progress: None,
                cancel: options.cancel.clone(),
            },
        )
    }));
    match solved {
        Err(_) => {
            row.message = Some("internal error: the solver panicked".into());
        }
        Ok(Err(SolveError::Validation(errors))) => {
            row.status = CaseStatus::Invalid;
            row.message = Some(errors.join("; "));
        }
        Ok(Err(SolveError::Solver(e))) => {
            row.message = Some(e.to_string());
        }
        Ok(Ok(solution)) => {
            row.status = if solution.aborted() {
                CaseStatus::Aborted
            } else if solution.converged() {
                CaseStatus::Converged
            } else {
                CaseStatus::NotConverged
            };
            match &solution {
                Solution::Steady(r) => {
                    row.iterations = Some(u64::from(r.iterations));
                    row.residual = Some(r.residual);
                }
                Solution::Transient(r) => {
                    row.iterations = Some(r.times.len().saturating_sub(1) as u64);
                }
            }
            let value = solution.to_value();
            row.outputs = selectors.iter().map(|s| s.pick(&value)).collect();
            if options.keep_solutions {
                row.solution = Some(solution);
            }
        }
    }
    finish(row)
}

/// The mode a sweep runs in, for messages.
#[must_use]
pub fn describe_mode(spec: &SweepSpec, config: &NetworkConfig) -> &'static str {
    mode_name(spec.mode.unwrap_or(config.settings.mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parameter_forms() {
        let p = SweepParam::parse_cli("a.b=1,2.5,x").unwrap();
        assert_eq!(p.values.unwrap(), vec![json!(1), json!(2.5), json!("x")]);
        let p = SweepParam::parse_cli("a=lin:0:1:5").unwrap();
        assert_eq!(
            p.expand().unwrap(),
            [0.0, 0.25, 0.5, 0.75, 1.0].map(|x| json!(x))
        );
        let p = SweepParam::parse_cli("a=log:1:100:3").unwrap();
        let v: Vec<f64> = p
            .expand()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect();
        assert!((v[1] - 10.0).abs() < 1e-12 && v[2] == 100.0);
        assert!(SweepParam::parse_cli("a=lin:1:2").is_err());
        assert!(
            SweepParam::parse_cli("a=log:0:2:3")
                .unwrap()
                .expand()
                .is_err()
        );
        assert!(SweepParam::parse_cli("nothing").is_err());
    }

    #[test]
    fn product_is_first_slowest_and_zip_needs_equal_lengths() {
        let mut spec = SweepSpec {
            parameters: vec![
                SweepParam::list("a", vec![json!(1), json!(2)]),
                SweepParam::list("b", vec![json!(10), json!(20), json!(30)]),
            ],
            ..Default::default()
        };
        let cases = spec.cases().unwrap();
        assert_eq!(cases.len(), 6);
        assert_eq!(cases[0], [json!(1), json!(10)]);
        assert_eq!(cases[1], [json!(1), json!(20)]);
        assert_eq!(cases[3], [json!(2), json!(10)]);
        spec.combine = Combine::Zip;
        assert!(spec.cases().is_err());
        spec.parameters[1].values = Some(vec![json!(10), json!(20)]);
        assert_eq!(spec.cases().unwrap().len(), 2);
    }

    #[test]
    fn spec_json_round_trip_and_rejection() {
        let spec = SweepSpec::from_json_str(
            r#"{"parameters":[{"path":"a","range":{"start":1,"stop":3,"num":3}}],"combine":"zip","outputs":["nodes.x.pressure:max"]}"#,
        )
        .unwrap();
        assert_eq!(spec.combine, Combine::Zip);
        assert_eq!(spec.cases().unwrap().len(), 3);
        assert!(SweepSpec::from_json_str(r#"{"parameters":[],"bogus":1}"#).is_err());
        assert!(
            SweepSpec::from_json_str(r#"{"parameters":[{"path":"a"}]}"#)
                .unwrap()
                .cases()
                .is_err()
        );
    }

    #[test]
    fn selectors_reduce_histories() {
        let result = json!({"nodes": {"t.1": {"pressure": [4.0, 2.0, 3.0, null]}}});
        let pick = |s: &str| Selector::parse(s).unwrap().pick(&result);
        assert_eq!(pick("nodes.t.1.pressure"), None); // final is null (non-finite)
        assert_eq!(pick("nodes.t.1.pressure:first"), Some(4.0));
        assert_eq!(pick("nodes.t.1.pressure:min"), Some(2.0));
        assert_eq!(pick("nodes.t.1.pressure:max"), Some(4.0));
        assert_eq!(pick("nodes.t.1.pressure:mean"), Some(3.0));
        assert!(Selector::parse("pressure").is_err());
        assert!(Selector::parse("zones.a.b").is_err());
        assert!(Selector::parse("nodes.a.b:median").is_err());
    }

    #[test]
    fn a_range_longer_than_the_case_cap_is_refused_before_it_is_allocated() {
        // Past the cap, and (for the CLI form) far past what memory could hold.
        let over = Range {
            start: 0.0,
            stop: 1.0,
            num: MAX_CASES + 1,
            scale: Scale::Linear,
        };
        assert_eq!(
            over.points().unwrap_err().to_string(),
            format!("the sweep exceeds {MAX_CASES} cases")
        );
        let err = SweepParam::parse_cli("a=lin:0:1:99999999999")
            .unwrap()
            .expand()
            .unwrap_err();
        assert!(err.to_string().contains("exceeds"), "{err}");
        assert!(
            Range {
                num: MAX_CASES,
                ..over
            }
            .points()
            .is_ok(),
            "the cap itself is allowed"
        );
    }

    #[test]
    fn a_zip_sweep_is_capped_like_a_product() {
        let long = |path| SweepParam::list(path, vec![json!(0); MAX_CASES + 1]);
        let spec = SweepSpec {
            parameters: vec![long("a"), long("b")],
            combine: Combine::Zip,
            ..Default::default()
        };
        let err = spec.cases().unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("the sweep exceeds {MAX_CASES} cases")
        );
    }

    #[test]
    fn error_messages_are_user_facing_text() {
        let text = |r: Result<SweepParam, SweepError>| r.unwrap_err().to_string();
        assert_eq!(
            text(SweepParam::parse_cli("nothing")),
            "expected PATH=VALUES, got \"nothing\""
        );
        assert_eq!(
            text(SweepParam::parse_cli("a=log:1:2")),
            "expected log:START:STOP:N, got \"log:1:2\""
        );
        assert_eq!(
            Selector::parse("zones.a.b").unwrap_err().to_string(),
            "output \"zones.a.b\": table must be one of nodes, branches, solidNodes, conductors, junctions"
        );
        assert_eq!(
            Selector::parse("nodes.a.b:median").unwrap_err().to_string(),
            "output \"nodes.a.b:median\": unknown reduction \"median\" (final, first, min, max, mean)"
        );
        assert_eq!(
            SweepSpec::from_json_str(r#"{"parameters":[],"mode":"sideways"}"#)
                .unwrap_err()
                .to_string()
                .split(" at line")
                .next(),
            Some("invalid sweep spec: unknown solve mode \"sideways\"")
        );
        let spec = SweepSpec::from_json_str(r#"{"parameters":[],"mode":"transient"}"#).unwrap();
        assert_eq!(spec.mode, Some(SolveMode::Transient));
        assert_eq!(
            SweepSpec::default().cases().unwrap_err().to_string(),
            "a sweep needs at least one parameter"
        );
    }
}
