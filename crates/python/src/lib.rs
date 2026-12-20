//! `openflume._openflume`: the native extension behind the `openflume` Python
//! package. It replaces the NDJSON/Node bridge: every function the bridge
//! served (`parseText`, `solve`, `fluidProperty`, ...) is a direct call into
//! `openflume-core` here.
//!
//! Conventions:
//!
//! * Models cross as plain Python dicts. Python → Rust goes through
//!   `serde_json::Value` (`to_value`); a non-finite float anywhere in a model
//!   is rejected with a `ConfigDecodeError` that names its path, instead of
//!   becoming `null`. Rust → Python results go through `pythonize`, so NaN and
//!   ±inf arrive as native floats (no `$num` encoding).
//! * Errors are built by `openflume.errors.from_payload`, so every failure
//!   is already the right `OpenFLUMEError` subclass when it reaches Python.
//! * Long calls (`solve`, `sweep`, property evaluation) release the GIL. A
//!   solve runs on a worker thread while the calling thread polls for progress
//!   events and signals every 50 ms: Ctrl-C cancels the solve through the
//!   core's `CancelToken`, and `KeyboardInterrupt` is raised once the worker
//!   has stopped.

use std::collections::HashMap;
use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use openflume_cli::assign::apply_to_config;
use openflume_cli::error::SolveError;
use openflume_cli::examples;
use openflume_cli::model::{Format, load_str, to_fn};
use openflume_cli::props::{self, PropError, PropValue};
use openflume_cli::run::{
    Progress, Solution, SolveOptions, mode_name, mode_override_warning, parse_mode, solve,
};
use openflume_cli::sweep::{SweepOptions, SweepSpec, run_sweep};
use openflume_core::combustion::{
    combustion_gas_bounds, list_combustion_propellants, lookup_combustion_gas,
};
use openflume_core::config::{ConfigDecodeError, decode_network_config_owned};
use openflume_core::fluid_assignment::set_real_fluid_backend;
use openflume_core::fluids::{
    CURATED_REAL_FLUIDS, FluidError, FluidModel, PropertyBackend, create_fluid_model_from_spec,
};
use openflume_core::model_advisor::assess_model_readiness;
use openflume_core::result_findings::{ResultRef, assess_result};
use openflume_core::schema::{
    CombustionPropellants, FluidSpec, NetworkConfig, SUPPORTED_CONFIG_VERSION, SolveMode,
    SteadyResult, TransientResult,
};
use openflume_core::solver::{CancelToken, SolverError};
use openflume_core::text::{ParseErrorSeverity, ParseErrorStage, parse_text};
use openflume_core::validate::validate_network;
use pyo3::exceptions::{PyTypeError, PyUserWarning};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use pythonize::{depythonize, pythonize};
use serde::Serialize;
use serde_json::{Map, Value, json};

/// Stack for solver worker threads; the solvers recurse through user
/// expressions and residual evaluation.
const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;
/// How often the calling thread wakes to check for Ctrl-C while a worker runs.
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Progress callbacks fire at most this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

// ── errors ─────────────────────────────────────────────────────────────────

/// Build the Python exception for a bridge-style error payload.
fn raise(py: Python<'_>, payload: Value) -> PyErr {
    let build = || -> PyResult<PyErr> {
        let from_payload = py.import("openflume.errors")?.getattr("from_payload")?;
        let payload = pythonize(py, &payload)?;
        Ok(PyErr::from_value(from_payload.call1((payload,))?))
    };
    match build() {
        Ok(e) | Err(e) => e,
    }
}

fn decode_error(py: Python<'_>, e: &ConfigDecodeError) -> PyErr {
    raise(
        py,
        json!({
            "type": "ConfigDecodeError",
            "message": e.message,
            "code": e.code.as_str(),
            "path": e.path,
        }),
    )
}

fn validation_error(py: Python<'_>, errors: &[String]) -> PyErr {
    raise(
        py,
        json!({
            "type": "ValidationError",
            "message": format!(
                "network failed validation ({} error{})",
                errors.len(),
                if errors.len() == 1 { "" } else { "s" }
            ),
            "errors": errors,
        }),
    )
}

fn value_error(py: Python<'_>, message: impl Into<String>) -> PyErr {
    raise(
        py,
        json!({ "type": "ValueError", "message": message.into() }),
    )
}

fn core_error(py: Python<'_>, kind: &str, message: impl Into<String>) -> PyErr {
    raise(py, json!({ "type": kind, "message": message.into() }))
}

/// The Python exception class a solver failure is raised as.  Fluid and
/// component failures keep their own classes; every other cause is a plain
/// `SolverError` (the enum is `#[non_exhaustive]`, so a new variant is one too
/// until it is given a class here).
fn solver_error_kind(e: &SolverError) -> &'static str {
    match e {
        SolverError::Fluid(_) => "FluidError",
        SolverError::Component(_) => "ComponentError",
        _ => "SolverError",
    }
}

fn solver_error(py: Python<'_>, e: &SolverError) -> PyErr {
    core_error(py, solver_error_kind(e), e.to_string())
}

fn solve_error(py: Python<'_>, e: &SolveError) -> PyErr {
    match e {
        SolveError::Validation(errors) => validation_error(py, errors),
        SolveError::Solver(e) => solver_error(py, e),
    }
}

fn prop_error(py: Python<'_>, e: &PropError) -> PyErr {
    match e {
        PropError::UnknownMethod(_) | PropError::Arity { .. } => value_error(py, e.to_string()),
        PropError::Fluid(FluidError::Unsupported(m)) => {
            raise(py, json!({ "type": "NotImplementedError", "message": m }))
        }
        PropError::Fluid(f) => core_error(py, "FluidError", f.to_string()),
    }
}

fn fluid_error(py: Python<'_>, e: &FluidError) -> PyErr {
    match e {
        FluidError::Unsupported(m) => {
            raise(py, json!({ "type": "NotImplementedError", "message": m }))
        }
        other => core_error(py, "FluidError", other.to_string()),
    }
}

// ── Python → serde_json ────────────────────────────────────────────────────

fn child_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// Convert a Python object to JSON. Dicts need string keys; tuples are lists;
/// objects with a `tolist()` (numpy arrays and scalars) are converted through
/// it. A non-finite float is a `ConfigDecodeError` at its path.
fn to_value(obj: &Bound<'_, PyAny>, path: &str) -> PyResult<Value> {
    let py = obj.py();
    if obj.is_none() {
        return Ok(Value::Null);
    }
    // bool is an int subclass: test it first.
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if obj.is_instance_of::<PyFloat>() {
        let x: f64 = obj.extract()?;
        return float_value(py, x, path);
    }
    if obj.is_instance_of::<PyInt>() {
        if let Ok(i) = obj.extract::<i64>() {
            return Ok(json!(i));
        }
        if let Ok(u) = obj.extract::<u64>() {
            return Ok(json!(u));
        }
        // Beyond 64 bits: a float is the closest JSON number.
        let x: f64 = obj.extract()?;
        return float_value(py, x, path);
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_str()?.to_string()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut map = Map::new();
        for (k, v) in d.iter() {
            let key = k.cast::<PyString>().map_err(|_| {
                PyTypeError::new_err(format!(
                    "{}: dict keys must be strings, got {}",
                    if path.is_empty() { "<root>" } else { path },
                    k.get_type()
                        .name()
                        .map(|n| n.to_string())
                        .unwrap_or_default()
                ))
            })?;
            let key = key.to_str()?.to_string();
            let child = child_path(path, &key);
            map.insert(key, to_value(&v, &child)?);
        }
        return Ok(Value::Object(map));
    }
    if let Ok(l) = obj.cast::<PyList>() {
        return seq_value(l.iter(), path);
    }
    if let Ok(t) = obj.cast::<PyTuple>() {
        return seq_value(t.iter(), path);
    }
    if obj.hasattr("tolist")? {
        let converted = obj.call_method0("tolist")?;
        return to_value(&converted, path);
    }
    Err(PyTypeError::new_err(format!(
        "{}: cannot convert {} to a model value",
        if path.is_empty() { "<root>" } else { path },
        obj.get_type().name()?
    )))
}

fn seq_value<'py>(items: impl Iterator<Item = Bound<'py, PyAny>>, path: &str) -> PyResult<Value> {
    items
        .enumerate()
        .map(|(i, v)| to_value(&v, &format!("{path}[{i}]")))
        .collect::<PyResult<Vec<_>>>()
        .map(Value::Array)
}

fn float_value(py: Python<'_>, x: f64, path: &str) -> PyResult<Value> {
    if !x.is_finite() {
        let shown = if x.is_nan() {
            "NaN"
        } else if x > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        };
        let message = if path.is_empty() {
            format!("expected a finite number, got {shown}")
        } else {
            format!("{path}: expected a finite number, got {shown}")
        };
        return Err(raise(
            py,
            json!({
                "type": "ConfigDecodeError",
                "message": message,
                "code": "invalid-type",
                "path": path,
            }),
        ));
    }
    Ok(json!(x))
}

/// Decode a Python model dict into a typed config (structural decoding).
fn decode(py: Python<'_>, config: &Bound<'_, PyAny>) -> PyResult<NetworkConfig> {
    let value = to_value(config, "")?;
    decode_network_config_owned(value).map_err(|e| decode_error(py, &e))
}

fn to_py<'py, T: Serialize + ?Sized>(py: Python<'py>, value: &T) -> PyResult<Bound<'py, PyAny>> {
    Ok(pythonize(py, value)?)
}

// ── worker thread with GIL-free waiting ────────────────────────────────────

enum Msg<E, T> {
    Event(E),
    Done(std::thread::Result<T>),
}

/// Run `work` on a worker thread while this thread polls for events and
/// signals with the GIL released between polls.
///
/// `on_event` runs on this thread with the GIL held. If it fails, or Python
/// reports a pending signal (Ctrl-C), `cancel` is triggered, the worker is
/// allowed to wind down, and that error is returned in place of the result.
fn run_polled<E, T>(
    py: Python<'_>,
    cancel: &CancelToken,
    mut on_event: impl FnMut(E) -> PyResult<()>,
    work: impl FnOnce(&(dyn Fn(E) + Sync)) -> T + Send,
) -> PyResult<std::thread::Result<T>>
where
    E: Send,
    T: Send,
{
    let (tx, rx) = mpsc::channel::<Msg<E, T>>();
    std::thread::scope(|scope| {
        let done_tx = tx.clone();
        std::thread::Builder::new()
            .name("openflume-solve".into())
            .stack_size(WORKER_STACK_BYTES)
            .spawn_scoped(scope, move || {
                let emit = |e: E| {
                    let _ = tx.send(Msg::Event(e));
                };
                let result = catch_unwind(AssertUnwindSafe(|| work(&emit)));
                let _ = done_tx.send(Msg::Done(result));
            })
            .map_err(|e| {
                core_error(
                    py,
                    "SolverError",
                    format!("cannot start a worker thread: {e}"),
                )
            })?;

        let mut rx = rx;
        let mut pending: Option<PyErr> = None;
        loop {
            let (back, msg) = py.detach(move || {
                let m = rx.recv_timeout(POLL_INTERVAL);
                (rx, m)
            });
            rx = back;
            match msg {
                Ok(Msg::Event(e)) => {
                    if pending.is_none()
                        && let Err(err) = on_event(e)
                    {
                        cancel.cancel();
                        pending = Some(err);
                    }
                }
                Ok(Msg::Done(result)) => {
                    return match pending {
                        Some(err) => Err(err),
                        None => Ok(result),
                    };
                }
                Err(RecvTimeoutError::Timeout) => {
                    if pending.is_none()
                        && let Err(err) = py.check_signals()
                    {
                        cancel.cancel();
                        pending = Some(err);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(core_error(py, "SolverError", "the worker thread vanished"));
                }
            }
        }
    })
}

/// Lock `mutex` even if a panic poisoned it.
///
/// Both mutexes of this module (the progress throttle and the fluid cache)
/// are only ever changed by one assignment, insert or clear, so a panic while
/// one is held cannot leave its data half updated; refusing every later call
/// of a long-lived Python process because of one panic would be worse.
fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Rate limiter for the worker side of progress events.
struct Throttle {
    last: Mutex<Option<Instant>>,
}

impl Throttle {
    fn new() -> Self {
        Throttle {
            last: Mutex::new(None),
        }
    }

    fn ready(&self, force: bool) -> bool {
        let mut last = lock_unpoisoned(&self.last);
        let now = Instant::now();
        if !force && last.is_some_and(|t| now.duration_since(t) < PROGRESS_INTERVAL) {
            return false;
        }
        *last = Some(now);
        true
    }
}

fn progress_dict<'py>(py: Python<'py>, p: &Progress) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match p {
        Progress::Steady {
            iteration,
            residual,
        } => {
            d.set_item("kind", "steady")?;
            d.set_item("iteration", iteration)?;
            d.set_item("residual", residual)?;
        }
        Progress::Transient {
            step,
            total_steps,
            time,
            end_time,
            dt,
        } => {
            d.set_item("kind", "transient")?;
            d.set_item("step", step)?;
            if let Some(n) = total_steps {
                d.set_item("totalSteps", n)?;
            }
            d.set_item("time", time)?;
            d.set_item("endTime", end_time)?;
            if let Some(dt) = dt {
                d.set_item("dt", dt)?;
            }
        }
    }
    Ok(d)
}

// ── module functions ───────────────────────────────────────────────────────

/// Package/core version (the workspace version).
#[pyfunction]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[pyfunction]
fn config_version() -> u32 {
    SUPPORTED_CONFIG_VERSION
}

/// Parse `.fn` text. Returns `{"config": dict | None, "errors": [...]}`;
/// each error has `message`, `stage` ("syntax" | "decode" | "validate"),
/// and `line` when known. `config` is set only when there are no errors.
#[pyfunction]
#[pyo3(name = "parse_text")]
fn parse_text_py<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
    let parsed = parse_text(text);
    let errors: Vec<Value> = parsed
        .errors
        .iter()
        .filter(|e| e.severity == ParseErrorSeverity::Error)
        .map(|e| {
            let mut o = json!({
                "message": e.message,
                "stage": match e.stage {
                    ParseErrorStage::Syntax => "syntax",
                    ParseErrorStage::Decode => "decode",
                    ParseErrorStage::Validate => "validate",
                    _ => "unknown",
                },
            });
            if let Some(line) = e.line {
                o["line"] = json!(line);
            }
            o
        })
        .collect();
    let out = PyDict::new(py);
    match (&parsed.config, errors.is_empty()) {
        (Some(c), true) => out.set_item("config", to_py(py, c)?)?,
        _ => out.set_item("config", py.None())?,
    }
    out.set_item("errors", to_py(py, &errors)?)?;
    Ok(out.into_any())
}

#[pyfunction]
fn serialize_text(py: Python<'_>, config: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(to_fn(&decode(py, config)?))
}

/// The config normalised by the structural decoder.
#[pyfunction]
fn decode_config<'py>(py: Python<'py>, config: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    to_py(py, &decode(py, config)?)
}

/// Semantic validation errors (`[]` = runnable).
#[pyfunction]
fn validate(py: Python<'_>, config: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let config = decode(py, config)?;
    Ok(py.detach(|| validate_network(&config)))
}

#[pyfunction]
fn readiness<'py>(py: Python<'py>, config: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    to_py(py, &assess_model_readiness(&decode(py, config)?))
}

/// Validate and solve. Returns `(mode, result_dict)`.  `backend`
/// (`"tabular"` / `"heos"`) overrides `params.backend` of every real fluid,
/// like the CLI's `solve --backend`.
#[pyfunction]
#[pyo3(name = "solve", signature = (config, mode=None, progress=None, backend=None))]
fn solve_py<'py>(
    py: Python<'py>,
    config: &Bound<'py, PyAny>,
    mode: Option<&str>,
    progress: Option<Bound<'py, PyAny>>,
    backend: Option<&str>,
) -> PyResult<(String, Bound<'py, PyAny>)> {
    let mut config = decode(py, config)?;
    if let Some(b) = backend {
        let b = PropertyBackend::parse(b).ok_or_else(|| {
            value_error(
                py,
                format!("unknown property backend {b:?}; expected \"tabular\" or \"heos\""),
            )
        })?;
        set_real_fluid_backend(&mut config, b);
    }
    let mode: Option<SolveMode> = match mode {
        None => None,
        Some(m) => Some(
            parse_mode(m).ok_or_else(|| value_error(py, format!("unknown solve mode {m:?}")))?,
        ),
    };
    let errors = validate_network(&config);
    if !errors.is_empty() {
        return Err(validation_error(py, &errors));
    }
    warn_mode_override(py, &config, mode)?;
    let cancel = CancelToken::new();
    let throttle = Throttle::new();
    let want_progress = progress.is_some();
    let outcome = run_polled(
        py,
        &cancel,
        |p: Progress| match &progress {
            Some(cb) => cb.call1((progress_dict(py, &p)?,)).map(|_| ()),
            None => Ok(()),
        },
        |emit| {
            solve(
                &config,
                SolveOptions {
                    mode,
                    on_progress: want_progress.then(|| {
                        Box::new(move |p: Progress| {
                            if throttle.ready(false) {
                                emit(p);
                            }
                        }) as Box<dyn FnMut(Progress)>
                    }),
                    cancel: Some(cancel.clone()),
                },
            )
        },
    )?;
    let solved = outcome
        .map_err(|_| core_error(py, "SolverError", "internal error: the solver panicked"))?;
    let solution = solved.map_err(|e| solve_error(py, &e))?;
    let mode_name = mode_name(solution.mode()).to_string();
    let result = match &solution {
        Solution::Steady(r) => to_py(py, r)?,
        Solution::Transient(r) => to_py(py, r)?,
    };
    Ok((mode_name, result))
}

/// A `UserWarning` naming what solving `config` in `mode` leaves out
/// ([`mode_override_warning`]), attributed to the caller of `Network.solve`
/// or `Network.sweep`.
fn warn_mode_override(
    py: Python<'_>,
    config: &NetworkConfig,
    mode: Option<SolveMode>,
) -> PyResult<()> {
    let Some(text) = mode.and_then(|m| mode_override_warning(config, m)) else {
        return Ok(());
    };
    let message = CString::new(text).expect("the warning has no NUL byte");
    let category = py.get_type::<PyUserWarning>();
    PyErr::warn(py, category.as_any(), &message, 2)
}

/// Post-solve findings for a model and one of its result dicts.
#[pyfunction]
#[pyo3(name = "assess_result")]
fn assess_result_py<'py>(
    py: Python<'py>,
    config: &Bound<'py, PyAny>,
    result: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let config = decode(py, config)?;
    // A transient result carries `times`; a steady one does not.
    let transient = result
        .cast::<PyDict>()
        .is_ok_and(|d| d.contains("times").unwrap_or(false));
    let bad =
        |e: pythonize::PythonizeError| value_error(py, format!("not a result of this solver: {e}"));
    let findings = if transient {
        let r: TransientResult = depythonize(result).map_err(bad)?;
        assess_result(Some(&config), Some(ResultRef::Transient(&r)))
    } else {
        let r: SteadyResult = depythonize(result).map_err(bad)?;
        assess_result(Some(&config), Some(ResultRef::Steady(&r)))
    };
    to_py(py, &findings)
}

/// The built-in examples: `[{slug, name, group, mode, file}]`.
#[pyfunction]
#[pyo3(name = "examples")]
fn examples_py<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    to_py(py, examples::list())
}

/// An example's config dict, by slug or name.
#[pyfunction]
fn example<'py>(py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyAny>> {
    let Some(info) = examples::find(name) else {
        let available: Vec<&str> = examples::list().iter().map(|e| e.name.as_str()).collect();
        return Err(raise(
            py,
            json!({
                "type": "KeyError",
                "message": format!("unknown example {name:?}"),
                "available": available,
            }),
        ));
    };
    let loaded = load_str(examples::source(info), Format::Fn)
        .map_err(|e| core_error(py, "ModelError", e.to_string()))?;
    to_py(py, &loaded.config)
}

/// `{"fluids": [...], "curated": [...], "incomp": [...]}` (`incomp`: the
/// CoolProp INCOMP coolants of the `incompCoolant` model).
#[pyfunction]
fn fluid_catalogue<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    to_py(
        py,
        &json!({
            "fluids": props::catalogue_json(),
            "curated": CURATED_REAL_FLUIDS,
            "incomp": props::incomp_catalogue_json(),
        }),
    )
}

type FluidCache = Mutex<HashMap<String, Arc<dyn FluidModel>>>;

/// Fluid models are cached per spec so repeated property calls reuse the EOS
/// state pool and its caches.
fn fluid_for(py: Python<'_>, spec: &Bound<'_, PyAny>) -> PyResult<Arc<dyn FluidModel>> {
    static CACHE: OnceLock<FluidCache> = OnceLock::new();
    let value = to_value(spec, "fluid")?;
    let key = value.to_string();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(f) = lock_unpoisoned(cache).get(&key) {
        return Ok(f.clone());
    }
    // `model` defaults to realFluid, like the bridge.
    let mut value = value;
    if let Value::Object(map) = &mut value {
        map.entry("model").or_insert_with(|| json!("realFluid"));
    }
    let spec: FluidSpec = serde_json::from_value(value)
        .map_err(|e| value_error(py, format!("invalid fluid spec: {e}")))?;
    let fluid = create_fluid_model_from_spec(&spec).map_err(|e| fluid_error(py, &e))?;
    let mut cache = lock_unpoisoned(cache);
    if cache.len() >= 64 {
        cache.clear();
    }
    cache.insert(key, fluid.clone());
    Ok(fluid)
}

fn prop_to_py<'py>(py: Python<'py>, v: &PropValue) -> PyResult<Bound<'py, PyAny>> {
    match v {
        PropValue::Number(x) => Ok(PyFloat::new(py, *x).into_any()),
        PropValue::State(s) => {
            let d = PyDict::new(py);
            d.set_item("T", s.t)?;
            d.set_item("rho", s.rho)?;
            d.set_item("quality", s.quality)?;
            d.set_item("mu", s.mu)?;
            d.set_item("k", s.k)?;
            d.set_item("cp", s.cp)?;
            d.set_item("phase", s.phase.as_str())?;
            Ok(d.into_any())
        }
    }
}

/// Evaluate `method` for each argument row. The first failing row raises.
#[pyfunction]
fn fluid_property<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    method: &str,
    rows: Vec<Vec<f64>>,
) -> PyResult<Bound<'py, PyList>> {
    let fluid = fluid_for(py, spec)?;
    let evaluated = py.detach(|| {
        rows.iter()
            .enumerate()
            .map(|(i, row)| props::evaluate(fluid.as_ref(), method, row).map_err(|e| (i, e)))
            .collect::<Result<Vec<_>, _>>()
    });
    match evaluated {
        Ok(values) => {
            let out = PyList::empty(py);
            for v in &values {
                out.append(prop_to_py(py, v)?)?;
            }
            Ok(out)
        }
        Err((i, e)) => {
            let err = prop_error(py, &e);
            if rows.len() > 1 {
                // Python >= 3.11: say where in the array it happened.
                let note = format!("at element {i} of {}", rows.len());
                let _ = err.value(py).call_method1("add_note", (note,));
            }
            Err(err)
        }
    }
}

#[pyfunction]
fn combustion_propellants<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let entries: Vec<Value> = list_combustion_propellants()
        .into_iter()
        .map(|p| {
            let b = combustion_gas_bounds(p);
            json!({
                "propellants": p,
                "bounds": {
                    "pcMinPa": b.pc_min_pa,
                    "pcMaxPa": b.pc_max_pa,
                    "ofMin": b.of_min,
                    "ofMax": b.of_max,
                },
            })
        })
        .collect();
    to_py(py, &entries)
}

#[pyfunction]
fn combustion_gas<'py>(
    py: Python<'py>,
    propellants: &str,
    pc: f64,
    of: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let p: CombustionPropellants = serde_json::from_value(json!(propellants)).map_err(|_| {
        value_error(
            py,
            format!(
                "unknown propellant pair {propellants:?} ({})",
                CombustionPropellants::ALL
                    .map(CombustionPropellants::as_str)
                    .join(", ")
            ),
        )
    })?;
    let r = lookup_combustion_gas(p, pc, of).map_err(|e| value_error(py, e.to_string()))?;
    to_py(
        py,
        &json!({ "state": r.state, "clampedPc": r.clamped_pc, "clampedOf": r.clamped_of }),
    )
}

/// Run a parameter sweep (see `openflume sweep` / docs/cli.md for the spec).
/// Returns the sweep table as a dict; with `keep_results`, each row also
/// carries its full `result`.
#[pyfunction]
#[pyo3(name = "sweep", signature = (config, spec, threads=None, keep_results=false, progress=None))]
fn sweep_py<'py>(
    py: Python<'py>,
    config: &Bound<'py, PyAny>,
    spec: &Bound<'py, PyAny>,
    threads: Option<usize>,
    keep_results: bool,
    progress: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let config = decode(py, config)?;
    let spec = SweepSpec::from_value(to_value(spec, "spec")?)
        .map_err(|e| value_error(py, e.to_string()))?;
    warn_mode_override(py, &config, spec.mode)?;
    let cancel = CancelToken::new();
    let throttle = Throttle::new();
    let want_progress = progress.is_some();
    let outcome = run_polled(
        py,
        &cancel,
        |(done, total): (usize, usize)| match &progress {
            Some(cb) => cb.call1((done, total)).map(|_| ()),
            None => Ok(()),
        },
        |emit| {
            let on_case = |done: usize, total: usize| {
                if want_progress && throttle.ready(done == total) {
                    emit((done, total));
                }
            };
            run_sweep(
                &config,
                &spec,
                &SweepOptions {
                    threads,
                    keep_solutions: keep_results,
                    cancel: Some(cancel.clone()),
                    on_case: Some(&on_case),
                },
            )
        },
    )?;
    let outcome = outcome
        .map_err(|_| core_error(py, "SolverError", "internal error: the sweep panicked"))?
        .map_err(|e| value_error(py, e.to_string()))?;

    let table = to_py(py, &outcome.to_json(false))?;
    if keep_results {
        let rows = table.get_item("rows")?;
        for (row, case) in rows.try_iter()?.zip(&outcome.rows) {
            if let Some(solution) = &case.solution {
                let result = match solution {
                    Solution::Steady(r) => to_py(py, r)?,
                    Solution::Transient(r) => to_py(py, r)?,
                };
                row?.set_item("result", result)?;
            }
        }
    }
    Ok(table)
}

/// A model with `{path: value}` assignments applied (the `--set` of the CLI),
/// returned as a config dict.
#[pyfunction]
fn assign<'py>(
    py: Python<'py>,
    config: &Bound<'py, PyAny>,
    assignments: &Bound<'py, PyDict>,
) -> PyResult<Bound<'py, PyAny>> {
    let config = decode(py, config)?;
    let mut list = Vec::new();
    for (k, v) in assignments.iter() {
        let path: String = k.extract()?;
        let value = to_value(&v, &path)?;
        list.push(
            openflume_cli::assign::Assignment::new(&path, value)
                .map_err(|e| value_error(py, e.to_string()))?,
        );
    }
    let patched = apply_to_config(&config, &list).map_err(|e| match e {
        openflume_cli::error::ModelError::Decode(d) => decode_error(py, &d),
        other => value_error(py, other.to_string()),
    })?;
    to_py(py, &patched)
}

#[pymodule]
fn _openflume(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(config_version, m)?)?;
    m.add_function(wrap_pyfunction!(parse_text_py, m)?)?;
    m.add_function(wrap_pyfunction!(serialize_text, m)?)?;
    m.add_function(wrap_pyfunction!(decode_config, m)?)?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(readiness, m)?)?;
    m.add_function(wrap_pyfunction!(solve_py, m)?)?;
    m.add_function(wrap_pyfunction!(assess_result_py, m)?)?;
    m.add_function(wrap_pyfunction!(examples_py, m)?)?;
    m.add_function(wrap_pyfunction!(example, m)?)?;
    m.add_function(wrap_pyfunction!(fluid_catalogue, m)?)?;
    m.add_function(wrap_pyfunction!(fluid_property, m)?)?;
    m.add_function(wrap_pyfunction!(combustion_propellants, m)?)?;
    m.add_function(wrap_pyfunction!(combustion_gas, m)?)?;
    m.add_function(wrap_pyfunction!(sweep_py, m)?)?;
    m.add_function(wrap_pyfunction!(assign, m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poisoned<T: Send + 'static>(value: T) -> Arc<Mutex<T>> {
        let mutex = Arc::new(Mutex::new(value));
        let held = Arc::clone(&mutex);
        let panicked = std::thread::spawn(move || {
            let _guard = held.lock().unwrap();
            panic!("poison the lock");
        })
        .join();
        assert!(panicked.is_err() && mutex.is_poisoned());
        mutex
    }

    #[test]
    fn the_progress_throttle_survives_a_poisoned_lock() {
        let throttle = Throttle {
            last: Arc::try_unwrap(poisoned(None)).expect("sole owner"),
        };
        assert!(throttle.ready(false), "first event is always let through");
        assert!(!throttle.ready(false), "the next one is rate limited");
        assert!(throttle.ready(true), "forced events are not");
    }

    #[test]
    fn solver_errors_map_to_their_python_exception_class() {
        use openflume_core::components::ComponentError;
        use openflume_core::fluids::FluidError;
        use openflume_core::transient::TransientStepCountError;

        let fluid = SolverError::from(FluidError::Property("x".into()));
        assert_eq!(solver_error_kind(&fluid), "FluidError");
        let component = SolverError::from(ComponentError::NoDualPath("valve"));
        assert_eq!(solver_error_kind(&component), "ComponentError");
        let steps = SolverError::from(TransientStepCountError::TooMany { steps: 1e9 });
        assert_eq!(solver_error_kind(&steps), "SolverError");
        // Formerly `SolverError::Message`: still a plain SolverError, same text.
        let typed = SolverError::NonPositiveDt;
        assert_eq!(solver_error_kind(&typed), "SolverError");
        assert_eq!(
            typed.to_string(),
            "Transient simulation requires settings.dt > 0"
        );
        let wrapped = SolverError::BranchPressureDrop {
            branch: "b1".into(),
            source: ComponentError::NoDualPath("valve"),
        };
        assert_eq!(solver_error_kind(&wrapped), "SolverError");
        assert_eq!(
            wrapped.to_string(),
            "branch b1: component `valve` has no dual-number pressure drop"
        );
    }

    #[test]
    fn a_poisoned_lock_still_yields_its_data() {
        let mutex = poisoned(vec![1, 2, 3]);
        assert_eq!(*lock_unpoisoned(&mutex), [1, 2, 3]);
    }
}
