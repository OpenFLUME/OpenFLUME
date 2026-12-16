//! Sandboxed compilation of user-authored branch components (Rhai).
//!
//! Port of `usercode/sandbox.ts`.  The TypeScript compiled trusted JavaScript
//! with `new Function`; here user components are [Rhai](https://rhai.rs)
//! scripts executed in a locked-down engine.
//!
//! # Source formats (`schema::ComponentSourceFormat`)
//!
//! * **`defineComponent`** (the default; the persisted name is kept): a script
//!   that declares a `metadata` map and the functions `pressure_drop(args)` and
//!   optionally `heat(args)`:
//!
//!   ```rhai
//!   const metadata = #{
//!       name: "my-k",
//!       label: "My resistance",
//!       params: [ #{ name: "K", label: "Loss coefficient", unit: "1", default: 2.0, min: 0.0 } ],
//!   };
//!
//!   fn pressure_drop(args) {
//!       let a = if args.area == () { 1.0e-4 } else { args.area };
//!       args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * a * a)
//!   }
//!   ```
//!
//! * **`inline`**: a bare script body evaluated with `args` in scope that
//!   yields the pressure drop in Pa, e.g. `return args.mdot * 1000.0;`.
//!
//! # `args` (a Rhai object map)
//!
//! `pressure_drop(args)`: `mdot` [kg/s, signed], `rho`, `mu`, `t` \[s\], `params`
//! (map of numbers: metadata defaults merged with branch overrides), and —
//! each *absent* (`()`) when unknown — `T` \[K\], `pFrom`, `pTo` \[Pa\], `area`
//! \[m²\], `fluid`.
//!
//! `heat(args)`: `mdot`, `Tup`, `cp`, `params`, and optionally `P`, `h`,
//! `area`, `fluid`.
//!
//! `fluid` is a branch-scoped, read-only property accessor with the methods
//! `density(P,T)`, `viscosity(P,T)`, `cp(P,T)`, `cv(P,T)`, `enthalpy(P,T)`,
//! `internalEnergy(P,T)`, `temperatureFromEnthalpy(P,h)`,
//! `saturationTemperature(P)`, `hSatLiquid(P)`, `hSatVapor(P)`,
//! `criticalPressure()`, `criticalTemperature()`.  A failed property
//! evaluation raises a script error (reported as an `evaluate`/`heat`
//! [`UserCodeError`]).
//!
//! # Sandbox
//!
//! The engine is built from the standard packages **without** the time
//! package (no clock → deterministic), has no module resolver (`import` fails),
//! `eval` is disabled, `print`/`debug` are discarded, and operation count,
//! call depth, expression depth, string/array/map sizes are bounded.  Rhai
//! functions cannot see global variables, so a component cannot keep state
//! between calls: the *purity contract* (same args in, same number out) is
//! enforced by the language rather than by documentation.  Scripts have no
//! file-system or network access at all.
//!
//! Runtime invocation wraps script errors and non-finite outputs in
//! [`UserCodeError`] carrying the source id and lifecycle phase.
//!
//! # Fluid calls and cancellation
//!
//! The operation limit does not bound wall time on its own: a fluid-property
//! method counts as ONE Rhai operation but runs a full equation-of-state
//! flash (tens of µs to ms uncached), so a loop of them could stall a solve
//! for minutes.  Each invocation is therefore also capped at
//! [`MAX_FLUID_CALLS`] property calls, and the solve's [`CancelToken`] is
//! polled before every property call and every [`CANCEL_POLL_OPS`]
//! operations.  The token reaches the engine through a thread-local scope
//! that `solve_state_step` enters ([`enter_cancel_scope`]): the component
//! call signature (`BranchComponent::pressure_drop`) carries no solver
//! options, and a solve runs on one thread, as the diagnostics counters
//! already assume.

use std::cell::RefCell;
use std::sync::Arc;

use indexmap::IndexMap;
use rhai::packages::{
    ArithmeticPackage, BasicArrayPackage, BasicBlobPackage, BasicFnPackage, BasicIteratorPackage,
    BasicMapPackage, BasicMathPackage, BasicStringPackage, CorePackage, LogicPackage,
    MoreStringPackage, Package,
};
use rhai::{
    AST, CallFnOptions, Dynamic, Engine, EvalAltResult, FLOAT, Map, Position, Scope,
    module_resolvers::DummyModuleResolver,
};

use crate::fluids::{FluidModel, FluidModelExt};
use crate::js_compat::js_number_to_string;
use crate::schema::{
    ComponentSourceFormat, MetadataVersion, UserComponentMetadata, UserComponentParamSpec,
};
use crate::solver::step::CancelToken;

/// Operations a single script call may execute before it is aborted.  Generous
/// for a closed-form law (hundreds of operations), small enough that a runaway
/// loop fails in milliseconds and deterministically (the count, unlike a
/// wall-clock timeout, is reproducible).
pub const MAX_OPERATIONS: u64 = 1_000_000;
const MAX_CALL_LEVELS: usize = 32;
const MAX_EXPR_DEPTH: usize = 64;
const MAX_FUNCTION_EXPR_DEPTH: usize = 32;
const MAX_STRING_SIZE: usize = 4096;
const MAX_ARRAY_SIZE: usize = 4096;
const MAX_MAP_SIZE: usize = 256;
/// Hard cap on user source size.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;
/// Fluid-property calls (`args.fluid.density(P, T)` …) a single script
/// invocation may make.  A closed-form law makes a handful; a user-side
/// march along a pipe with a few thousand sub-steps (bounded anyway by
/// the 4096-element array limit if it stores them) stays under it.  At ~10–100 µs per
/// uncached flash the cap bounds one invocation to roughly 0.1–1 s, where
/// the operation limit alone allowed ~10⁶ flashes (minutes).
pub const MAX_FLUID_CALLS: u32 = 10_000;
/// Rhai operations between polls of the cancel token: frequent enough that a
/// pure-arithmetic loop stops within microseconds, sparse enough that the
/// poll (a thread-local read and an atomic load) is not on every operation.
pub const CANCEL_POLL_OPS: u64 = 256;

/// Per-thread state of the script invocation in progress.
#[derive(Default)]
struct Invocation {
    cancel: Option<CancelToken>,
    fluid_calls: u32,
    /// Why the sandbox itself stopped the script, if it did.
    trip: Option<UserCodeErrorKind>,
}

thread_local! {
    static INVOCATION: RefCell<Invocation> = RefCell::new(Invocation::default());
}

/// Guard returned by [`enter_cancel_scope`]; restores the enclosing token on
/// drop.
#[must_use = "the scope ends when the guard is dropped"]
pub struct CancelScope {
    previous: Option<CancelToken>,
}

/// Make `token` the cancel token user scripts on this thread observe until
/// the returned guard is dropped.  Nested scopes restore the outer token.
pub fn enter_cancel_scope(token: Option<&CancelToken>) -> CancelScope {
    let previous =
        INVOCATION.with_borrow_mut(|inv| std::mem::replace(&mut inv.cancel, token.cloned()));
    CancelScope { previous }
}

impl Drop for CancelScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        INVOCATION.with_borrow_mut(|inv| inv.cancel = previous);
    }
}

fn scope_cancelled() -> bool {
    INVOCATION.with_borrow(|inv| inv.cancel.as_ref().is_some_and(CancelToken::is_cancelled))
}

/// Reset the per-invocation counters before a script call.
fn begin_invocation() {
    INVOCATION.with_borrow_mut(|inv| {
        inv.fluid_calls = 0;
        inv.trip = None;
    });
}

/// Classify a failed invocation: the sandbox's own trip, if it set one.
fn take_trip() -> Option<UserCodeErrorKind> {
    INVOCATION.with_borrow_mut(|inv| inv.trip.take())
}

/// Gate in front of every fluid-property flash: honours cancellation and
/// enforces [`MAX_FLUID_CALLS`].
fn before_fluid_call() -> Result<(), Box<EvalAltResult>> {
    INVOCATION.with_borrow_mut(|inv| {
        if inv.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            inv.trip = Some(UserCodeErrorKind::Cancelled);
            return Err(Box::new(EvalAltResult::ErrorTerminated(
                Dynamic::UNIT,
                Position::NONE,
            )));
        }
        inv.fluid_calls += 1;
        if inv.fluid_calls > MAX_FLUID_CALLS {
            inv.trip = Some(UserCodeErrorKind::FluidCallLimit);
            return Err(Box::new(EvalAltResult::ErrorRuntime(
                "fluid-property call limit exceeded".into(),
                Position::NONE,
            )));
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UserCodePhase {
    Compile,
    Define,
    Evaluate,
    Heat,
}

impl UserCodePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            UserCodePhase::Compile => "compile",
            UserCodePhase::Define => "define",
            UserCodePhase::Evaluate => "evaluate",
            UserCodePhase::Heat => "heat",
        }
    }
}

/// What stopped a user script.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UserCodeErrorKind {
    /// The script itself failed (syntax, runtime error, bad result, Rhai
    /// limits).
    #[default]
    Script,
    /// More than [`MAX_FLUID_CALLS`] fluid-property calls in one invocation.
    FluidCallLimit,
    /// The solve's cancel token fired during the invocation.
    Cancelled,
}

/// A user-code failure, naming the source and lifecycle phase.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("[{source_id}] {}: {message}", .phase.as_str())]
pub struct UserCodeError {
    pub source_id: String,
    pub phase: UserCodePhase,
    pub message: String,
    pub kind: UserCodeErrorKind,
}

impl UserCodeError {
    pub fn new(source_id: &str, phase: UserCodePhase, message: impl Into<String>) -> Self {
        Self {
            source_id: source_id.to_string(),
            phase,
            message: message.into(),
            kind: UserCodeErrorKind::Script,
        }
    }

    /// A failed invocation, classified by the sandbox's trip (if any).
    fn invocation(source_id: &str, phase: UserCodePhase, e: &EvalAltResult) -> Self {
        let kind = take_trip().unwrap_or(if matches!(e, EvalAltResult::ErrorTerminated(..)) {
            UserCodeErrorKind::Cancelled
        } else {
            UserCodeErrorKind::Script
        });
        let message = match kind {
            UserCodeErrorKind::Script => script_error(e),
            UserCodeErrorKind::FluidCallLimit => format!(
                "more than {MAX_FLUID_CALLS} fluid-property calls in one call; each runs a full \
                 equation-of-state flash, so hoist repeated calls out of loops"
            ),
            UserCodeErrorKind::Cancelled => "cancelled".to_string(),
        };
        Self {
            kind,
            ..Self::new(source_id, phase, message)
        }
    }
}

/// Read-only, class-agnostic fluid-property view supplied by the solver.  It is
/// scoped to the branch's working fluid so this contract remains valid when
/// networks gain per-branch fluids.
#[derive(Clone)]
pub struct UserFluidAccessor(Arc<dyn FluidModel>);

impl UserFluidAccessor {
    pub fn new(fluid: Arc<dyn FluidModel>) -> Self {
        Self(fluid)
    }
}

impl std::fmt::Debug for UserFluidAccessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UserFluidAccessor")
    }
}

/// Arguments handed to a user `pressure_drop` function.
#[derive(Debug, Clone)]
pub struct UserPressureDropArgs<'a> {
    /// kg/s, signed
    pub mdot: f64,
    /// kg/m³
    pub rho: f64,
    /// Pa·s
    pub mu: f64,
    /// s
    pub t: f64,
    /// K, upstream temperature when known
    pub temperature: Option<f64>,
    pub p_from: Option<f64>,
    pub p_to: Option<f64>,
    /// m², contextual flow area if configured
    pub area: Option<f64>,
    pub params: &'a IndexMap<String, f64>,
    pub fluid: Option<&'a Arc<dyn FluidModel>>,
}

/// Arguments handed to a user `heat` function.
#[derive(Debug, Clone)]
pub struct UserHeatArgs<'a> {
    /// kg/s, signed
    pub mdot: f64,
    /// K, upstream temperature
    pub t_up: f64,
    /// J/kg/K
    pub cp: f64,
    pub p: Option<f64>,
    pub h: Option<f64>,
    pub area: Option<f64>,
    pub params: &'a IndexMap<String, f64>,
    pub fluid: Option<&'a Arc<dyn FluidModel>>,
}

fn script_error(e: &EvalAltResult) -> String {
    e.to_string()
}

fn number_arg(v: &Dynamic) -> Result<f64, Box<EvalAltResult>> {
    if let Ok(f) = v.as_float() {
        Ok(f)
    } else if let Ok(i) = v.as_int() {
        Ok(i as FLOAT)
    } else {
        Err(Box::new(EvalAltResult::ErrorRuntime(
            format!("expected a number, got {}", v.type_name()).into(),
            Position::NONE,
        )))
    }
}

fn fluid_error(e: crate::fluids::FluidError) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(
        e.to_string().into(),
        Position::NONE,
    ))
}

/// Register the fluid accessor type and its read-only methods.
fn register_fluid_accessor(engine: &mut Engine) {
    type R = Result<FLOAT, Box<EvalAltResult>>;
    engine.register_type_with_name::<UserFluidAccessor>("Fluid");

    macro_rules! pt_method {
        ($name:literal, $method:ident) => {
            engine.register_fn(
                $name,
                |f: &mut UserFluidAccessor, p: Dynamic, t: Dynamic| -> R {
                    let (p, t) = (number_arg(&p)?, number_arg(&t)?);
                    before_fluid_call()?;
                    f.0.$method(p, t).map_err(fluid_error)
                },
            );
        };
    }
    macro_rules! p_method {
        ($name:literal, $method:ident) => {
            engine.register_fn($name, |f: &mut UserFluidAccessor, p: Dynamic| -> R {
                let p = number_arg(&p)?;
                before_fluid_call()?;
                f.0.$method(p).map_err(fluid_error)
            });
        };
    }
    pt_method!("density", density);
    pt_method!("viscosity", viscosity);
    pt_method!("cp", cp);
    pt_method!("cv", cv);
    pt_method!("enthalpy", enthalpy);
    pt_method!("internalEnergy", internal_energy);
    pt_method!("temperatureFromEnthalpy", temperature_from_enthalpy);
    p_method!("saturationTemperature", saturation_temperature);
    p_method!("hSatLiquid", h_sat_liquid);
    p_method!("hSatVapor", h_sat_vapor);
    engine.register_fn("criticalPressure", |f: &mut UserFluidAccessor| -> FLOAT {
        f.0.critical_pressure()
    });
    engine.register_fn(
        "criticalTemperature",
        |f: &mut UserFluidAccessor| -> FLOAT { f.0.critical_temperature() },
    );
}

/// Replaces `BasicMathPackage`'s transcendental functions (same names and
/// signatures, which take precedence over package functions) with
/// [`crate::math`], so a user component evaluates to the same bits on every
/// platform; the package versions call the platform libm.  Not covered: the
/// `**` operator, which Rhai evaluates inline through `f64::powf`/`powi`
/// unless fast operators are disabled for the whole engine (a slowdown of
/// every arithmetic operation in every script: measured ~60 % on an
/// arithmetic-heavy component law); a known limitation in docs/usercode.md.
fn register_deterministic_math(engine: &mut Engine) {
    use crate::math;
    engine.register_fn("sin", math::sin);
    engine.register_fn("cos", math::cos);
    engine.register_fn("tan", math::tan);
    engine.register_fn("sinh", math::sinh);
    engine.register_fn("cosh", math::cosh);
    engine.register_fn("tanh", math::tanh);
    engine.register_fn("asin", math::asin);
    engine.register_fn("acos", math::acos);
    engine.register_fn("atan", math::atan);
    // Rhai's two-argument `atan(x, y)` is `x.atan2(y)`.
    engine.register_fn("atan", math::atan2);
    engine.register_fn("asinh", math::asinh);
    engine.register_fn("acosh", math::acosh);
    engine.register_fn("atanh", math::atanh);
    engine.register_fn("hypot", math::hypot);
    engine.register_fn("exp", math::exp);
    engine.register_fn("ln", math::ln);
    // `log(x, base)` is `f64::log`, i.e. ln(x) / ln(base); `log(x)` is log10.
    engine.register_fn("log", |x: FLOAT, base: FLOAT| math::ln(x) / math::ln(base));
    engine.register_fn("log", math::log10);
}

/// The locked-down engine every user script runs in.  See the module docs.
fn sandbox_engine() -> Engine {
    let mut engine = Engine::new_raw();
    // Everything the standard package has except the time package: no clock,
    // so every evaluation is deterministic.
    CorePackage::new().register_into_engine(&mut engine);
    LogicPackage::new().register_into_engine(&mut engine);
    ArithmeticPackage::new().register_into_engine(&mut engine);
    BasicStringPackage::new().register_into_engine(&mut engine);
    BasicMathPackage::new().register_into_engine(&mut engine);
    BasicArrayPackage::new().register_into_engine(&mut engine);
    BasicBlobPackage::new().register_into_engine(&mut engine);
    BasicMapPackage::new().register_into_engine(&mut engine);
    BasicIteratorPackage::new().register_into_engine(&mut engine);
    BasicFnPackage::new().register_into_engine(&mut engine);
    MoreStringPackage::new().register_into_engine(&mut engine);
    register_deterministic_math(&mut engine);

    // No `import`: scripts cannot reach any module (file or otherwise).
    engine.set_module_resolver(DummyModuleResolver::new());
    engine.disable_symbol("eval");
    engine.on_print(|_| {});
    engine.on_debug(|_, _, _| {});

    engine.set_max_operations(MAX_OPERATIONS);
    engine.set_max_call_levels(MAX_CALL_LEVELS);
    engine.set_max_expr_depths(MAX_EXPR_DEPTH, MAX_FUNCTION_EXPR_DEPTH);
    engine.set_max_string_size(MAX_STRING_SIZE);
    engine.set_max_array_size(MAX_ARRAY_SIZE);
    engine.set_max_map_size(MAX_MAP_SIZE);
    // Returning `Some` terminates the script (`ErrorTerminated`).
    engine.on_progress(|ops| {
        (ops % CANCEL_POLL_OPS == 0 && scope_cancelled()).then_some(Dynamic::UNIT)
    });

    register_fluid_accessor(&mut engine);
    engine
}

fn check_source(source: &str, source_id: &str) -> Result<(), UserCodeError> {
    if source.trim().is_empty() {
        return Err(UserCodeError::new(
            source_id,
            UserCodePhase::Compile,
            "source must be a non-empty string",
        ));
    }
    if source.len() > MAX_SOURCE_BYTES {
        return Err(UserCodeError::new(
            source_id,
            UserCodePhase::Compile,
            format!("source exceeds {MAX_SOURCE_BYTES} bytes"),
        ));
    }
    Ok(())
}

/// A compiled, validated user component.
#[derive(Clone)]
pub struct UserComponentDefinition {
    pub metadata: UserComponentMetadata,
    engine: Arc<Engine>,
    ast: Arc<AST>,
    has_heat: bool,
    /// Set for `inline`-format entries (no declared metadata, no heat).
    inline: Option<InlinePressureDrop>,
}

impl std::fmt::Debug for UserComponentDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UserComponentDefinition")
            .field("metadata", &self.metadata)
            .field("has_heat", &self.has_heat)
            .finish_non_exhaustive()
    }
}

fn float_or_int(v: &Dynamic) -> Option<f64> {
    v.as_float()
        .ok()
        .or_else(|| v.as_int().ok().map(|i| i as f64))
}

fn define_err(source_id: &str, msg: impl Into<String>) -> UserCodeError {
    UserCodeError::new(source_id, UserCodePhase::Define, msg)
}

fn string_field(m: &Map, key: &str) -> Option<String> {
    m.get(key).and_then(|v| v.clone().into_string().ok())
}

fn parse_metadata(raw: &Dynamic, source_id: &str) -> Result<UserComponentMetadata, UserCodeError> {
    let Some(meta) = raw.read_lock::<Map>().map(|m| m.clone()) else {
        return Err(define_err(
            source_id,
            "metadata.name (non-empty string) is required",
        ));
    };
    let name = match string_field(&meta, "name") {
        Some(n) if !n.is_empty() => n,
        _ => {
            return Err(define_err(
                source_id,
                "metadata.name (non-empty string) is required",
            ));
        }
    };
    let mut params = None;
    if let Some(p) = meta.get("params")
        && !p.is_unit()
    {
        let Ok(arr) = p.clone().into_array() else {
            return Err(define_err(source_id, "metadata.params must be an array"));
        };
        let mut specs = Vec::with_capacity(arr.len());
        for entry in arr {
            let Some(pm) = entry.read_lock::<Map>().map(|m| m.clone()) else {
                return Err(define_err(
                    source_id,
                    "each metadata.params entry requires a non-empty name",
                ));
            };
            let pname = match string_field(&pm, "name") {
                Some(n) if !n.is_empty() => n,
                _ => {
                    return Err(define_err(
                        source_id,
                        "each metadata.params entry requires a non-empty name",
                    ));
                }
            };
            let default = match pm.get("default").and_then(float_or_int) {
                Some(d) if d.is_finite() => d,
                _ => {
                    return Err(define_err(
                        source_id,
                        format!("param \"{pname}\" requires a finite numeric default"),
                    ));
                }
            };
            specs.push(UserComponentParamSpec {
                name: pname,
                label: string_field(&pm, "label"),
                unit: string_field(&pm, "unit"),
                default,
                min: pm.get("min").and_then(float_or_int),
                max: pm.get("max").and_then(float_or_int),
            });
        }
        params = Some(specs);
    }
    let version = meta.get("version").and_then(|v| {
        if let Ok(s) = v.clone().into_string() {
            Some(MetadataVersion::Text(s))
        } else {
            float_or_int(v).map(MetadataVersion::Number)
        }
    });
    Ok(UserComponentMetadata {
        name,
        label: string_field(&meta, "label"),
        description: string_field(&meta, "description"),
        version,
        params,
    })
}

/// Compile a `defineComponent`-format script into a validated
/// [`UserComponentDefinition`].  The script's top level IS executed once here
/// (to obtain `metadata`; it can only declare — functions cannot see globals,
/// and the engine is deterministic and bounded) — use
/// [`check_user_code_syntax`] for a no-execution syntax check.
pub fn compile_user_component(
    source: &str,
    source_id: &str,
) -> Result<UserComponentDefinition, UserCodeError> {
    check_source(source, source_id)?;
    let engine = sandbox_engine();
    let ast = engine
        .compile(source)
        .map_err(|e| UserCodeError::new(source_id, UserCodePhase::Compile, e.to_string()))?;

    let mut scope = Scope::new();
    engine
        .run_ast_with_scope(&mut scope, &ast)
        .map_err(|e| define_err(source_id, script_error(&e)))?;

    let Some(raw_meta) = scope.get_value::<Dynamic>("metadata") else {
        return Err(define_err(
            source_id,
            "source did not declare `metadata` (const metadata = #{ name: \"…\", … })",
        ));
    };
    let metadata = parse_metadata(&raw_meta, source_id)?;

    let mut has_pd = false;
    let mut has_heat = false;
    for f in ast.iter_functions() {
        if f.params.len() == 1 {
            match f.name {
                "pressure_drop" => has_pd = true,
                "heat" => has_heat = true,
                _ => {}
            }
        }
    }
    if !has_pd {
        return Err(define_err(
            source_id,
            "pressure_drop(args) function is required",
        ));
    }
    Ok(UserComponentDefinition {
        metadata,
        engine: Arc::new(engine),
        ast: Arc::new(ast),
        has_heat,
        inline: None,
    })
}

fn args_map_common(
    params: &IndexMap<String, f64>,
    area: Option<f64>,
    fluid: Option<&Arc<dyn FluidModel>>,
) -> Map {
    let mut m = Map::new();
    let mut pm = Map::new();
    for (k, v) in params {
        pm.insert(k.as_str().into(), Dynamic::from_float(*v));
    }
    m.insert("params".into(), Dynamic::from_map(pm));
    if let Some(a) = area {
        m.insert("area".into(), Dynamic::from_float(a));
    }
    if let Some(f) = fluid {
        m.insert(
            "fluid".into(),
            Dynamic::from(UserFluidAccessor::new(f.clone())),
        );
    }
    m
}

fn set(m: &mut Map, key: &str, v: f64) {
    m.insert(key.into(), Dynamic::from_float(v));
}

fn pressure_drop_map(a: &UserPressureDropArgs<'_>) -> Map {
    let mut m = args_map_common(a.params, a.area, a.fluid);
    set(&mut m, "mdot", a.mdot);
    set(&mut m, "rho", a.rho);
    set(&mut m, "mu", a.mu);
    set(&mut m, "t", a.t);
    if let Some(v) = a.temperature {
        set(&mut m, "T", v);
    }
    if let Some(v) = a.p_from {
        set(&mut m, "pFrom", v);
    }
    if let Some(v) = a.p_to {
        set(&mut m, "pTo", v);
    }
    m
}

fn heat_map(a: &UserHeatArgs<'_>) -> Map {
    let mut m = args_map_common(a.params, a.area, a.fluid);
    set(&mut m, "mdot", a.mdot);
    set(&mut m, "Tup", a.t_up);
    set(&mut m, "cp", a.cp);
    if let Some(v) = a.p {
        set(&mut m, "P", v);
    }
    if let Some(v) = a.h {
        set(&mut m, "h", v);
    }
    m
}

/// Why a script result is not a finite number; `Display` is how the result
/// is shown inside the error message ("... non-finite value (NaN) ...").
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
enum ScriptResultError {
    #[error("{}", js_number_to_string(*.0))]
    NonFinite(f64),
    #[error("undefined")]
    Undefined,
    #[error("a {0}")]
    WrongType(String),
}

/// Interpret a script result as a finite number (`int` results are accepted).
fn finite_result(r: &Dynamic) -> Result<f64, ScriptResultError> {
    match float_or_int(r) {
        Some(v) if v.is_finite() => Ok(v),
        Some(v) => Err(ScriptResultError::NonFinite(v)),
        None if r.is_unit() => Err(ScriptResultError::Undefined),
        None => Err(ScriptResultError::WrongType(r.type_name().to_string())),
    }
}

impl UserComponentDefinition {
    /// Wrap an inline pressure-drop body as a definition with `metadata.name`
    /// only and no heat callback.
    pub fn from_inline(name: &str, inline: InlinePressureDrop) -> Self {
        Self {
            metadata: UserComponentMetadata {
                name: name.to_string(),
                label: None,
                description: None,
                version: None,
                params: None,
            },
            engine: inline.engine.clone(),
            ast: inline.ast.clone(),
            has_heat: false,
            inline: Some(inline),
        }
    }

    pub fn has_heat(&self) -> bool {
        self.has_heat
    }

    fn call(&self, name: &str, map: Map) -> Result<Dynamic, Box<EvalAltResult>> {
        begin_invocation();
        let mut scope = Scope::new();
        // eval_ast(false): call the function only; never re-run the top-level
        // statements.
        self.engine.call_fn_with_options(
            CallFnOptions::new().eval_ast(false).rewind_scope(true),
            &mut scope,
            &self.ast,
            name,
            (Dynamic::from_map(map),),
        )
    }

    /// Returns the pressure drop in Pa (positive = drop in the from→to
    /// direction) or a [`UserCodeError`] in phase `evaluate`.
    pub fn pressure_drop(
        &self,
        args: &UserPressureDropArgs<'_>,
        source_id: &str,
    ) -> Result<f64, UserCodeError> {
        if let Some(inline) = &self.inline {
            return inline.call(args);
        }
        let r = self
            .call("pressure_drop", pressure_drop_map(args))
            .map_err(|e| UserCodeError::invocation(source_id, UserCodePhase::Evaluate, &e))?;
        finite_result(&r).map_err(|shown| {
            UserCodeError::new(
                source_id,
                UserCodePhase::Evaluate,
                format!(
                    "pressureDrop returned non-finite value ({shown}) at mdot={}",
                    js_number_to_string(args.mdot)
                ),
            )
        })
    }

    /// Optional heat rate to the stream in W (`0` when the definition has no
    /// `heat` function).
    pub fn heat(&self, args: &UserHeatArgs<'_>, source_id: &str) -> Result<f64, UserCodeError> {
        if !self.has_heat {
            return Ok(0.0);
        }
        let r = self
            .call("heat", heat_map(args))
            .map_err(|e| UserCodeError::invocation(source_id, UserCodePhase::Heat, &e))?;
        finite_result(&r).map_err(|shown| {
            UserCodeError::new(
                source_id,
                UserCodePhase::Heat,
                format!(
                    "heat returned non-finite value ({shown}) at mdot={}",
                    js_number_to_string(args.mdot)
                ),
            )
        })
    }
}

/// An `inline`-format pressure-drop body (a Rhai script body evaluated with
/// `args` in scope).  The body is NOT executed at compile time.
#[derive(Clone)]
pub struct InlinePressureDrop {
    engine: Arc<Engine>,
    ast: Arc<AST>,
    source_id: String,
}

impl std::fmt::Debug for InlinePressureDrop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InlinePressureDrop")
            .field("source_id", &self.source_id)
            .finish_non_exhaustive()
    }
}

impl InlinePressureDrop {
    pub fn call(&self, args: &UserPressureDropArgs<'_>) -> Result<f64, UserCodeError> {
        begin_invocation();
        let mut scope = Scope::new();
        scope.push("args", Dynamic::from_map(pressure_drop_map(args)));
        let r = self
            .engine
            .eval_ast_with_scope::<Dynamic>(&mut scope, &self.ast)
            .map_err(|e| UserCodeError::invocation(&self.source_id, UserCodePhase::Evaluate, &e))?;
        finite_result(&r).map_err(|shown| {
            UserCodeError::new(
                &self.source_id,
                UserCodePhase::Evaluate,
                format!("pressure drop must be a finite number (got {shown})"),
            )
        })
    }
}

/// Compile an inline pressure-drop body.  The body is NOT executed here.
pub fn compile_inline_pressure_drop(
    source: &str,
    source_id: &str,
) -> Result<InlinePressureDrop, UserCodeError> {
    check_source(source, source_id)?;
    let engine = sandbox_engine();
    let ast = engine
        .compile(source)
        .map_err(|e| UserCodeError::new(source_id, UserCodePhase::Compile, e.to_string()))?;
    Ok(InlinePressureDrop {
        engine: Arc::new(engine),
        ast: Arc::new(ast),
        source_id: source_id.to_string(),
    })
}

/// No-execution syntax check for user source.  Compiles but never evaluates.
/// Returns `None` on success, or an error message.  Used by validation.
pub fn check_user_code_syntax(source: &str, _format: ComponentSourceFormat) -> Option<String> {
    if source.trim().is_empty() {
        return Some("code must be a non-empty string".to_string());
    }
    if source.len() > MAX_SOURCE_BYTES {
        return Some(format!("code exceeds {MAX_SOURCE_BYTES} bytes"));
    }
    let engine = sandbox_engine();
    engine.compile(source).err().map(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script's `tanh`/`exp`/`ln` are `crate::math` (V8's `Math.*`), not
    /// the package's platform-libm versions.  The arguments are ones where
    /// Apple libm rounds differently from V8, so on macOS this fails if the
    /// override is lost.
    #[test]
    fn script_math_is_deterministic_math() {
        let engine = sandbox_engine();
        let eval = |src: &str| engine.eval::<FLOAT>(src).unwrap();
        assert_eq!(eval("tanh(-0.6095918701605332)"), -0.5438397419718279);
        assert_eq!(eval("(-0.6095918701605332).tanh()"), -0.5438397419718279);
        assert_eq!(eval("exp(1.8030017733615011)"), 6.067834417918029);
        assert_eq!(eval("ln(3.7170973648297316)"), 1.312943085437941);
        assert_eq!(eval("log(1000.0)"), crate::math::log10(1000.0));
        assert_eq!(
            eval("log(8.0, 2.0)"),
            crate::math::ln(8.0) / crate::math::ln(2.0)
        );
        assert_eq!(eval("atan(1.0, 2.0)"), crate::math::atan2(1.0, 2.0));
    }
}
