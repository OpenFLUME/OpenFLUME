//! STATIC model formula bindings.
//!
//! Scalar Property Panel inputs (the allowlist of `formula_fields`, typed as
//! `schema::Param`) may hold a formula object instead of a literal SI number:
//!
//! ```text
//! volume: { expr: "pipe('seg1').volume" }
//! area:   { expr: "pipe('seg1').surfaceArea" }
//! ```
//!
//! Formulas are written in the SAFE expression language of
//! `usercode::expression` (hand-written tokenizer/Pratt parser/tree evaluator
//! — no `eval`) and are resolved ONCE, at validation/solve entry, against a
//! STATIC view of the model. They are never evaluated during a transient step
//! or a Newton iteration, so a binding cannot feed solver state back into the
//! residual/Jacobian. The solver always receives an immutable, fully-resolved
//! numeric clone ([`ResolvedNetworkConfig`]); the user's model config keeps
//! the formula objects untouched.
//!
//! # Static scope (all values SI)
//!
//! ```text
//! pipe('id')       → { length, diameter, roughness, elevationChange?,
//!                      area, volume, surfaceArea }   (area/volume/
//!                      surfaceArea derived from the RESOLVED length/diameter)
//! heatedPipe('id') → pipe's set plus { ua, wallTemperature }
//! bend('id')       → { diameter, angle, rOverD, roughness?, area }
//! branch('id')     → the branch component's statically stored numeric
//!                    properties (any component type; no derived values)
//! node('id')       → configured pressure, temperature, volume, heatInput,
//!                    position.{x,y,z} (and z as an alias of position.z;
//!                    never solved runtime state)
//! conductor('id')  → the conductor's stored numeric properties
//!                    (conduction: k?, area, length — k when a plain
//!                    number or a `{ expr }` formula; table/material/
//!                    T-equation forms are not bindable; convection: h?,
//!                    area, correlation.{diameter, flowArea,
//!                    axialPosition, …}; radiation: emissivity,
//!                    area, viewFactor)
//! solid('id')      → { mass?, temperature, position? }
//! reg('name')      → initial register values only (config.registers);
//!                    logic-rule writes at solve time are NOT visible here
//! helpers          → circleArea(d), circleDiameter(a),
//!                    cylinderVolume(L, d), cylinderArea(L, d), plus the
//!                    expression builtins (min/max/sqrt/…/pi)
//! ```
//!
//! Reference ids must be string LITERALS: `pipe('seg1')`, never `pipe(name)`.
//! Unknown ids, unknown properties, entity-type mismatches, non-finite
//! results, and dependency cycles (self or multi-field) are all reported as
//! readable, field-path-attributed error strings.
//!
//! Deliberately NOT in scope (static-phase enforcement): `t`, `dt`, solver
//! state (P/T/rho/mdot/…), and logic-mutated registers. Referencing them
//! fails with the expression engine's "Unknown identifier" error.
//!
//! # Implementation notes
//!
//! * The result is an owned [`ResolvedNetworkConfig`] whether or not formulas
//!   are present (a clone); callers that only need to know whether anything was
//!   resolved can check `resolved.is_empty()`.
//! * A `ResolvedNetworkConfig` is immutable by construction (it only derefs to
//!   `&NetworkConfig`).
//! * Malformed formula objects (`{ expr: 42 }`) cannot exist in a typed
//!   `Param`; the decoder rejects them. The "expected a number or
//!   `{ expr: string }`" error survives for a non-finite literal.
//! * Static views are `ExprObject`s whose properties are computed on read
//!   (JS getters); a failing read propagates through
//!   [`ExprObject::try_get`].

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use indexmap::{IndexMap, IndexSet};

use crate::geometry::with_derived_geometry;
use crate::schema::{
    Branch, BranchComponent, ComponentFieldValue, ComponentKind, ConductionK, Conductor,
    ConductorType, Correlation, FluidNode, NetworkConfig, Param, ParamSlot, ResolvedNetworkConfig,
    SolidNode, SolidPropertySpec,
};
use crate::usercode::expression::{
    CompiledExpression, ExprNode, ExprObject, ExpressionError, Scope, Value, compile_expression,
};

/* ------------------------------------------------------------------ */
/* Public API                                                          */
/* ------------------------------------------------------------------ */

/// Successful static parameter resolution: `config` is the resolved network
/// (a clone with every formula replaced by a finite SI number and derived
/// geometry filled) and `resolved` maps each bound field path (e.g.
/// `branch 'seg1'.diameter`) to its resolved value, in evaluation order.
#[derive(Debug, Clone)]
pub struct ResolvedParameters {
    pub config: ResolvedNetworkConfig,
    pub resolved: IndexMap<String, f64>,
}

/// Result of static parameter resolution: the resolved network, or readable
/// field-path-attributed error strings.
pub type ParameterResolution = Result<ResolvedParameters, Vec<String>>;

/// Why one formula binding did not resolve.  `Display` is the user-facing
/// message (it names the field path), the same text the string entry points
/// ([`resolve_network_parameters`], `validate_network`) return.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum BindingError {
    /// A literal at a bindable position is not a finite number.
    #[error("Parameter binding {path}: expected a number or {{ expr: string }}")]
    NotANumber { path: String },
    /// The expression does not compile, is rejected by the static analysis
    /// (no such property, wrong accessor use) or fails while evaluating;
    /// `message` is the expression engine's wording.
    #[error("Parameter binding {path}: {message}")]
    Expression { path: String, message: String },
    /// `accessor('id')` names an entity (`what`: "branch", "fluid node", ...)
    /// that does not exist.
    #[error(
        "Parameter binding {path}: {}",
        unknown_reference_text(accessor, id, what)
    )]
    UnknownReference {
        path: String,
        accessor: &'static str,
        id: String,
        what: &'static str,
    },
    /// The expression evaluated to NaN or infinity.
    #[error("Parameter binding {path}: {}", non_finite_text(*.value))]
    NonFinite { path: String, value: f64 },
    /// The bound fields depend on each other in a loop; `chain` lists the
    /// field paths around it, ending where it started.
    #[error("Parameter binding cycle: {}", .chain.join(" → "))]
    Cycle { chain: Vec<String> },
}

/// `kind('id') references unknown <what> 'id'`: shared by the static analysis
/// and the evaluator, which report the same condition.
fn unknown_reference_text(accessor: &str, id: &str, what: &str) -> String {
    format!("{accessor}('{id}') references unknown {what} '{id}'")
}

/// A typed accessor (`pipe`, `heatedPipe`, `bend`) was given a branch of
/// another component kind.
fn type_mismatch_text(accessor: &str, id: &str, actual: ComponentKind) -> String {
    format!(
        "{accessor}('{id}') type mismatch: branch '{id}' is a {}",
        actual.as_str()
    )
}

fn non_finite_text(value: f64) -> String {
    format!(
        "expression evaluated to {}, which is not a finite number",
        crate::js_compat::js_number_to_string(value)
    )
}

fn binding_messages(errors: Vec<BindingError>) -> Vec<String> {
    errors.into_iter().map(|e| e.to_string()).collect()
}

/// Formula bindings failed to resolve; used by callers that cannot proceed on
/// failure (solver entry points, the context builder).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{caller}: invalid parameter bindings:\n{}", .errors.iter().map(|e| format!("  - {e}")).collect::<Vec<_>>().join("\n"))]
pub struct ParameterBindingsError {
    pub caller: String,
    pub errors: Vec<BindingError>,
}

/// Type guard for the JSON formula-object form `{ expr: string }`.
pub fn is_parameter_expression(value: &serde_json::Value) -> bool {
    value
        .as_object()
        .is_some_and(|m| matches!(m.get("expr"), Some(serde_json::Value::String(_))))
}

/// [`resolve_network_parameters`] for callers that cannot proceed on failure —
/// the solver entry points and the context builder. One message template,
/// naming the caller, instead of one copy per entry point.
pub fn resolve_network_parameters_or_err(
    config: &NetworkConfig,
    caller: &str,
) -> Result<ResolvedNetworkConfig, ParameterBindingsError> {
    resolve_network_parameters_typed(config)
        .map(|r| r.config)
        .map_err(|errors| ParameterBindingsError {
            caller: caller.to_string(),
            errors,
        })
}

/// Resolve every formula-bound field of `config` against the static model
/// scope. Pure: the input is never mutated.
///
/// A config with zero formula objects resolves to its own (derived-geometry
/// filled) copy with an empty `resolved` map — existing literal configs keep
/// exact behaviour through `validate_network` / `solve_steady` /
/// `solve_transient`.
///
/// This function NEVER calls `validate_network` (no recursive validation);
/// `validate_network` calls this, then validates the resolved clone.
pub fn resolve_network_parameters(config: &NetworkConfig) -> ParameterResolution {
    resolve_network_parameters_typed(config).map_err(binding_messages)
}

/// [`resolve_network_parameters`] with typed errors: the same failures in the
/// same order.
pub fn resolve_network_parameters_typed(
    config: &NetworkConfig,
) -> Result<ResolvedParameters, Vec<BindingError>> {
    let mut clone = config.clone();
    let (bindings, mut errors) = collect_bindings(&mut clone);
    if !errors.is_empty() {
        return Err(errors);
    }
    if bindings.is_empty() {
        // No formula objects at any bindable position: apply derived geometry
        // then return.
        return finish(with_derived_geometry(&clone).into_owned(), IndexMap::new());
    }

    let index = Arc::new(ModelIndex::new(Arc::new(config.clone())));

    // Compile + statically analyze each binding (literal-id enforcement,
    // entity/property checks, dependency edges to other bound fields).
    let mut compiled: HashMap<&str, CompiledExpression> = HashMap::new();
    let mut deps: HashMap<&str, IndexSet<String>> = HashMap::new();
    let bound_paths: HashSet<&str> = bindings.iter().map(|b| b.path.as_str()).collect();
    for binding in &bindings {
        let ast = match compile_expression(&binding.expr) {
            Ok(ast) => ast,
            Err(e) => {
                errors.push(BindingError::Expression {
                    path: binding.path.clone(),
                    message: e.message,
                });
                continue;
            }
        };
        let analysis = analyze_expression(&ast.ast, &binding.path, &index);
        errors.extend(analysis.errors);
        deps.insert(
            &binding.path,
            analysis
                .deps
                .into_iter()
                .filter(|d| bound_paths.contains(d.as_str()))
                .collect(),
        );
        compiled.insert(&binding.path, ast);
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // Dependency graph → topological evaluation order; cycles are readable.
    let paths: Vec<&str> = bindings.iter().map(|b| b.path.as_str()).collect();
    let order =
        topological_order(&paths, &deps).map_err(|chain| vec![BindingError::Cycle { chain }])?;

    // Evaluate dependencies-first against the static scope. A binding whose
    // own dependency failed is skipped quietly — the root error is already
    // reported and a secondary "depends on …" message adds no information.
    let ctx = Ctx {
        index: index.clone(),
        resolved: Arc::new(Mutex::new(HashMap::new())),
    };
    let scope = build_static_scope(&ctx);
    let mut resolved_so_far: IndexMap<String, f64> = IndexMap::new();
    let mut failed: HashSet<&str> = HashSet::new();
    for path in order {
        let binding_deps = &deps[path];
        if binding_deps.iter().any(|d| failed.contains(d.as_str())) {
            failed.insert(path);
            continue;
        }
        match evaluate_finite(&compiled[path], &scope) {
            Ok(value) => {
                ctx.set_resolved(path, value);
                resolved_so_far.insert(path.to_string(), value);
            }
            Err(failure) => {
                errors.push(failure.at(path));
                failed.insert(path);
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // Resolved clone: apply each resolved number, then derive geometry.
    clone.visit_params_mut(&mut |path, mut slot| {
        if slot.formula().is_some()
            && let Some(v) = resolved_so_far.get(path)
        {
            slot.set_value(*v);
        }
    });
    finish(with_derived_geometry(&clone).into_owned(), resolved_so_far)
}

fn finish(
    config: NetworkConfig,
    resolved: IndexMap<String, f64>,
) -> Result<ResolvedParameters, Vec<BindingError>> {
    match ResolvedNetworkConfig::new(config) {
        Ok(config) => Ok(ResolvedParameters { config, resolved }),
        Err(e) => Err(vec![BindingError::Expression {
            path: e.path.clone(),
            message: e.to_string(),
        }]),
    }
}

/// Why an expression produced no usable number, before it is attached to a
/// field path.
enum EvalFailure {
    Expression(String),
    NonFinite(f64),
}

impl EvalFailure {
    fn at(self, path: &str) -> BindingError {
        let path = path.to_string();
        match self {
            EvalFailure::Expression(message) => BindingError::Expression { path, message },
            EvalFailure::NonFinite(value) => BindingError::NonFinite { path, value },
        }
    }

    /// The message without a field path (an expression outside any field).
    fn message(self) -> String {
        match self {
            EvalFailure::Expression(message) => message,
            EvalFailure::NonFinite(value) => non_finite_text(value),
        }
    }
}

fn evaluate_finite(expr: &CompiledExpression, scope: &Scope) -> Result<f64, EvalFailure> {
    let value = expr
        .evaluate_number(scope)
        .map_err(|e| EvalFailure::Expression(e.message))?;
    if !value.is_finite() {
        return Err(EvalFailure::NonFinite(value));
    }
    Ok(value)
}

/// UI-facing alias of [`resolve_network_parameters`] — same pure,
/// non-throwing contract; intended for property-panel/sweep previews that
/// want to display resolved values without running validation.
pub fn preview_network_parameters(config: &NetworkConfig) -> ParameterResolution {
    resolve_network_parameters(config)
}

/// Evaluate one static expression against `config`'s model scope. Existing
/// formula bindings are resolved first (same as
/// [`preview_network_parameters`]); the expression itself need not be stored
/// on a bindable field.
///
/// Used by the property-panel preview when the field's `{ expr }` is known
/// but the snapshot's `resolved` map does not list that field path.
pub fn evaluate_static_expression(config: &NetworkConfig, expr: &str) -> Result<f64, Vec<String>> {
    let resolution = resolve_network_parameters(config);
    let (for_scope, seed): (NetworkConfig, HashMap<String, f64>) = match &resolution {
        Ok(r) => (
            r.config.as_ref().clone(),
            r.resolved.iter().map(|(k, v)| (k.clone(), *v)).collect(),
        ),
        Err(_) => (config.clone(), HashMap::new()),
    };
    let ctx = Ctx {
        index: Arc::new(ModelIndex::new(Arc::new(for_scope))),
        resolved: Arc::new(Mutex::new(seed)),
    };
    let scope = build_static_scope(&ctx);
    let compiled = compile_expression(expr).map_err(|e| vec![e.message])?;
    evaluate_finite(&compiled, &scope).map_err(|e| vec![e.message()])
}

/// Readable field paths — used in `resolved` keys and error messages.
fn node_path(id: &str, field: &str) -> String {
    format!("node '{id}'.{field}")
}
fn branch_path(id: &str, field: &str) -> String {
    format!("branch '{id}'.{field}")
}
fn conductor_path(id: &str, field: &str) -> String {
    format!("conductor '{id}'.{field}")
}
fn solid_path(id: &str, field: &str) -> String {
    format!("solid '{id}'.{field}")
}

/* ------------------------------------------------------------------ */
/* Binding collection                                                  */
/* ------------------------------------------------------------------ */

struct BindingSite {
    path: String,
    expr: String,
}

/// Every formula at a bindable position, in model order. Walks the config
/// through [`NetworkConfig::visit_params_mut`] (the typed form of the
/// `formula_fields` allowlist, in the same visiting order).
fn collect_bindings(config: &mut NetworkConfig) -> (Vec<BindingSite>, Vec<BindingError>) {
    let mut bindings = Vec::new();
    let mut errors = Vec::new();
    config.visit_params_mut(&mut |path, slot| {
        if let Some(expr) = slot.formula() {
            bindings.push(BindingSite {
                path: path.to_string(),
                expr: expr.to_string(),
            });
        } else if let ParamSlot::Param(Param::Value(v)) = &slot
            && !v.is_finite()
        {
            errors.push(BindingError::NotANumber {
                path: path.to_string(),
            });
        }
    });
    (bindings, errors)
}

/* ------------------------------------------------------------------ */
/* Model index + static-scope views                                    */
/* ------------------------------------------------------------------ */

struct ModelIndex {
    config: Arc<NetworkConfig>,
    branches: HashMap<String, usize>,
    nodes: HashMap<String, usize>,
    conductors: HashMap<String, usize>,
    solids: HashMap<String, usize>,
}

impl ModelIndex {
    fn new(config: Arc<NetworkConfig>) -> Self {
        // Later duplicates win, like a JS `new Map(entries)`.
        let ids = |ids: Vec<&str>| -> HashMap<String, usize> {
            ids.into_iter()
                .enumerate()
                .map(|(i, id)| (id.to_string(), i))
                .collect()
        };
        ModelIndex {
            branches: ids(config.branches.iter().map(|b| b.id.as_str()).collect()),
            nodes: ids(config.nodes.iter().map(|n| n.id.as_str()).collect()),
            conductors: ids(config
                .conductors
                .iter()
                .flatten()
                .map(|c| c.id.as_str())
                .collect()),
            solids: ids(config
                .solid_nodes
                .iter()
                .flatten()
                .map(|s| s.id.as_str())
                .collect()),
            config,
        }
    }

    fn branch(&self, id: &str) -> Option<&Branch> {
        self.branches.get(id).map(|i| &self.config.branches[*i])
    }

    fn node(&self, id: &str) -> Option<&FluidNode> {
        self.nodes.get(id).map(|i| &self.config.nodes[*i])
    }

    fn conductor(&self, id: &str) -> Option<&Conductor> {
        let i = *self.conductors.get(id)?;
        self.config.conductors.as_ref()?.get(i)
    }

    fn solid(&self, id: &str) -> Option<&SolidNode> {
        let i = *self.solids.get(id)?;
        self.config.solid_nodes.as_ref()?.get(i)
    }

    /// Initial register value, when it exists and is finite.
    fn register(&self, name: &str) -> Option<f64> {
        self.config
            .registers
            .as_ref()?
            .get(name)
            .copied()
            .filter(|v| v.is_finite())
    }
}

type NumFn = Arc<dyn Fn() -> Result<f64, ExpressionError> + Send + Sync>;
type Getter = Box<dyn Fn() -> Result<Value, ExpressionError> + Send + Sync>;

/// A scope object whose properties are computed lazily on access.
struct LazyView(Vec<(String, Getter)>);

impl ExprObject for LazyView {
    fn get(&self, name: &str) -> Option<Value> {
        self.try_get(name).ok().flatten()
    }

    fn try_get(&self, name: &str) -> Result<Option<Value>, ExpressionError> {
        match self.0.iter().find(|(k, _)| k == name) {
            Some((_, getter)) => getter().map(Some),
            None => Ok(None),
        }
    }
}

struct ViewBuilder(Vec<(String, Getter)>);

impl ViewBuilder {
    fn new() -> Self {
        ViewBuilder(Vec::new())
    }

    fn num(&mut self, name: &str, f: &NumFn) {
        let f = f.clone();
        self.0
            .push((name.to_string(), Box::new(move || f().map(Value::Number))));
    }

    fn view(&mut self, name: &str, view: Value) {
        self.0
            .push((name.to_string(), Box::new(move || Ok(view.clone()))));
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn build(self) -> Value {
        Value::object(LazyView(self.0))
    }
}

#[derive(Clone)]
struct Ctx {
    index: Arc<ModelIndex>,
    /// Values of already-resolved dependency fields; read through the
    /// accessors, so evaluation in topological order always sees them.
    resolved: Arc<Mutex<HashMap<String, f64>>>,
}

fn eval_err(message: impl Into<String>) -> ExpressionError {
    ExpressionError::evaluate(message)
}

impl Ctx {
    fn set_resolved(&self, path: &str, value: f64) {
        self.resolved
            .lock()
            .expect("resolved-values lock poisoned")
            .insert(path.to_string(), value);
    }

    /// Value of a possibly-bound field: resolved value wins, else literal.
    fn field(&self, path: String, literal: Option<&Param>, what: String) -> NumFn {
        let ctx = self.clone();
        let literal = literal.cloned();
        Arc::new(move || {
            let resolved = ctx
                .resolved
                .lock()
                .expect("resolved-values lock poisoned")
                .get(&path)
                .copied();
            if let Some(v) = resolved {
                return Ok(v);
            }
            match &literal {
                Some(Param::Expr { .. }) => {
                    // Topological order guarantees the dependency resolved
                    // first; reaching this means a bug in the dependency
                    // analysis — fail loudly.
                    Err(eval_err(format!(
                        "{what} has not been resolved yet (internal ordering error)"
                    )))
                }
                Some(Param::Value(v)) if v.is_finite() => Ok(*v),
                _ => Err(eval_err(format!("{what} is not a finite number"))),
            }
        })
    }
}

fn derived(f: impl Fn() -> Result<f64, ExpressionError> + Send + Sync + 'static) -> NumFn {
    Arc::new(f)
}

fn literal_number(v: f64, what: String) -> NumFn {
    Arc::new(move || {
        if v.is_finite() {
            Ok(v)
        } else {
            Err(eval_err(format!("{what} is not a finite number")))
        }
    })
}

fn circle_area_of(d: f64) -> f64 {
    (std::f64::consts::PI * d * d) / 4.0
}

fn id_arg(args: &[Value], kind: &str) -> Result<String, ExpressionError> {
    match args.first() {
        Some(Value::String(s)) => Ok(s.to_string()),
        _ => Err(eval_err(format!(
            "{kind}(...) requires a string-literal id"
        ))),
    }
}

fn num_arg(args: &[Value], i: usize, name: &str) -> Result<f64, ExpressionError> {
    match args.get(i) {
        Some(Value::Number(n)) if n.is_finite() => Ok(*n),
        _ => Err(eval_err(format!("{name} requires finite number arguments"))),
    }
}

/// The fields every `pipe` / `heatedPipe` carries, by reference.
fn pipe_fields(c: &BranchComponent) -> Option<(&Param, &Param, &Param, Option<&Param>)> {
    match c {
        BranchComponent::Pipe {
            length,
            diameter,
            roughness,
            elevation_change,
            ..
        }
        | BranchComponent::HeatedPipe {
            length,
            diameter,
            roughness,
            elevation_change,
            ..
        } => Some((length, diameter, roughness, elevation_change.as_ref())),
        _ => None,
    }
}

fn pipe_getters(ctx: &Ctx, b: &Branch) -> Result<ViewBuilder, ExpressionError> {
    let id = b.id.as_str();
    let Some((length, diameter, roughness, elevation)) = pipe_fields(&b.component) else {
        return Err(eval_err(type_mismatch_text("pipe", id, b.component.kind())));
    };
    let l = ctx.field(
        branch_path(id, "length"),
        Some(length),
        format!("pipe('{id}').length"),
    );
    let d = ctx.field(
        branch_path(id, "diameter"),
        Some(diameter),
        format!("pipe('{id}').diameter"),
    );
    let mut v = ViewBuilder::new();
    v.num("length", &l);
    v.num("diameter", &d);
    v.num(
        "roughness",
        &ctx.field(
            branch_path(id, "roughness"),
            Some(roughness),
            format!("pipe('{id}').roughness"),
        ),
    );
    {
        let d = d.clone();
        v.num("area", &derived(move || Ok(circle_area_of(d()?))));
    }
    {
        let (l, d) = (l.clone(), d.clone());
        v.num("volume", &derived(move || Ok(l()? * circle_area_of(d()?))));
    }
    {
        let (l, d) = (l, d);
        v.num(
            "surfaceArea",
            &derived(move || Ok(std::f64::consts::PI * d()? * l()?)),
        );
    }
    if let Some(e) = elevation {
        v.num(
            "elevationChange",
            &ctx.field(
                branch_path(id, "elevationChange"),
                Some(e),
                format!("pipe('{id}').elevationChange"),
            ),
        );
    }
    Ok(v)
}

fn heated_pipe_getters(ctx: &Ctx, b: &Branch) -> Result<ViewBuilder, ExpressionError> {
    let id = b.id.as_str();
    let BranchComponent::HeatedPipe {
        ua,
        wall_temperature,
        ..
    } = &b.component
    else {
        return Err(eval_err(type_mismatch_text(
            "heatedPipe",
            id,
            b.component.kind(),
        )));
    };
    let mut v = pipe_getters(ctx, b)?;
    v.num(
        "ua",
        &ctx.field(
            branch_path(id, "ua"),
            Some(ua),
            format!("heatedPipe('{id}').ua"),
        ),
    );
    v.num(
        "wallTemperature",
        &ctx.field(
            branch_path(id, "wallTemperature"),
            Some(wall_temperature),
            format!("heatedPipe('{id}').wallTemperature"),
        ),
    );
    Ok(v)
}

fn bend_getters(ctx: &Ctx, b: &Branch) -> Result<ViewBuilder, ExpressionError> {
    let id = b.id.as_str();
    let BranchComponent::Bend {
        diameter,
        angle,
        r_over_d,
        roughness,
    } = &b.component
    else {
        return Err(eval_err(type_mismatch_text("bend", id, b.component.kind())));
    };
    let d = ctx.field(
        branch_path(id, "diameter"),
        Some(diameter),
        format!("bend('{id}').diameter"),
    );
    let mut v = ViewBuilder::new();
    v.num("diameter", &d);
    v.num(
        "angle",
        &literal_number(*angle, format!("bend('{id}').angle")),
    );
    v.num(
        "rOverD",
        &ctx.field(
            branch_path(id, "rOverD"),
            Some(r_over_d),
            format!("bend('{id}').rOverD"),
        ),
    );
    v.num("area", &derived(move || Ok(circle_area_of(d()?))));
    if let Some(r) = roughness {
        v.num(
            "roughness",
            &ctx.field(
                branch_path(id, "roughness"),
                Some(r),
                format!("bend('{id}').roughness"),
            ),
        );
    }
    Ok(v)
}

/// `branch('id')`: statically STORED numeric component properties only.
fn branch_getters(ctx: &Ctx, b: &Branch) -> Result<ViewBuilder, ExpressionError> {
    let bindable = b.component.kind().bindable_fields();
    let id = b.id.as_str();
    let mut v = ViewBuilder::new();
    for (key, value) in b.component.stored_fields() {
        match value {
            ComponentFieldValue::Number(n) => {
                v.num(key, &literal_number(n, format!("branch('{id}').{key}")));
            }
            ComponentFieldValue::Expression(expr) if bindable.contains(&key) => {
                v.num(
                    key,
                    &ctx.field(
                        branch_path(id, key),
                        Some(&Param::expr(expr)),
                        format!("branch('{id}').{key}"),
                    ),
                );
            }
            // Tables, schedules, strings, booleans, {kTable}, params: not
            // numeric static properties — simply not exposed.
            ComponentFieldValue::Expression(_) | ComponentFieldValue::Other => {}
        }
    }
    Ok(v)
}

fn position_view(
    ctx: &Ctx,
    path_of: &dyn Fn(&str) -> String,
    what_of: &dyn Fn(&str) -> String,
    pos: &crate::schema::PhysicalPosition,
) -> ViewBuilder {
    let mut v = ViewBuilder::new();
    for (axis, p) in [("x", &pos.x), ("y", &pos.y), ("z", &pos.z)] {
        if let Some(p) = p {
            let field = format!("position.{axis}");
            v.num(axis, &ctx.field(path_of(&field), Some(p), what_of(&field)));
        }
    }
    v
}

fn node_getters(ctx: &Ctx, n: &FluidNode) -> ViewBuilder {
    let id = n.id.as_str();
    let mut v = ViewBuilder::new();
    for (key, p) in [
        ("pressure", &n.pressure),
        ("temperature", &n.temperature),
        ("heatInput", &n.heat_input),
    ] {
        if let Some(p) = p {
            v.num(
                key,
                &ctx.field(node_path(id, key), Some(p), format!("node('{id}').{key}")),
            );
        }
    }
    if let Some(p) = &n.volume {
        v.num(
            "volume",
            &ctx.field(
                node_path(id, "volume"),
                Some(p),
                format!("node('{id}').volume"),
            ),
        );
    }
    if let Some(pos) = &n.position {
        let pos_view = position_view(
            ctx,
            &|f| node_path(id, f),
            &|f| format!("node('{id}').{f}"),
            pos,
        );
        if let Some(z) = &pos.z {
            v.num(
                "z",
                &ctx.field(
                    node_path(id, "position.z"),
                    Some(z),
                    format!("node('{id}').position.z"),
                ),
            );
        }
        if !pos_view.is_empty() {
            v.view("position", pos_view.build());
        }
    }
    v
}

fn conductor_getters(ctx: &Ctx, c: &Conductor) -> ViewBuilder {
    let id = c.id.as_str();
    let field = |name: &str, literal: Option<&Param>| {
        ctx.field(
            conductor_path(id, name),
            literal,
            format!("conductor('{id}').{name}"),
        )
    };
    let mut v = ViewBuilder::new();
    match &c.spec {
        ConductorType::Conduction { k, area, length } => {
            v.num("area", &field("area", Some(area)));
            v.num("length", &field("length", Some(length)));
            if let ConductionK::Property(SolidPropertySpec::Constant(k)) = k {
                v.num("k", &literal_number(*k, format!("conductor('{id}').k")));
            }
        }
        ConductorType::Convection {
            h,
            area,
            correlation,
        } => {
            v.num("area", &field("area", Some(area)));
            if let Some(h) = h {
                v.num("h", &field("h", Some(h)));
            }
            if let Some(corr) = correlation {
                let mut cv = ViewBuilder::new();
                cv.num(
                    "diameter",
                    &field("correlation.diameter", corr.diameter.as_ref()),
                );
                for name in CORRELATION_FIELD_NAMES {
                    if let Some(p) = correlation_param(corr, name) {
                        let full = format!("correlation.{name}");
                        cv.num(name, &field(&full, Some(p)));
                    }
                }
                v.view("correlation", cv.build());
            }
        }
        ConductorType::Radiation {
            emissivity,
            area,
            view_factor,
        } => {
            v.num("emissivity", &field("emissivity", Some(emissivity)));
            v.num("area", &field("area", Some(area)));
            v.num("viewFactor", &field("viewFactor", Some(view_factor)));
        }
        ConductorType::HeatPipe(hp) => {
            for (name, p) in hp.params() {
                if let Some(p) = p {
                    v.num(name, &field(name, Some(p)));
                }
            }
        }
        ConductorType::Thermoelectric(te) => {
            for (name, p) in te.params() {
                if let Some(p) = p {
                    v.num(name, &field(name, Some(p)));
                }
            }
        }
    }
    v
}

/// Correlation sub-fields beyond `diameter` that the static view exposes.
const CORRELATION_FIELD_NAMES: [&str; 6] = [
    "flowArea",
    "axialPosition",
    "inletLiquidReynolds",
    "segmentLength",
    "frontEnergyFactor",
    "rewetHysteresisOffsetK",
];

fn correlation_param<'a>(corr: &'a Correlation, name: &str) -> Option<&'a Param> {
    match name {
        "diameter" => corr.diameter.as_ref(),
        "flowArea" => corr.flow_area.as_ref(),
        "axialPosition" => corr.axial_position.as_ref(),
        "inletLiquidReynolds" => corr.inlet_liquid_reynolds.as_ref(),
        "segmentLength" => corr.segment_length.as_ref(),
        "frontEnergyFactor" => corr.front_energy_factor.as_ref(),
        "rewetHysteresisOffsetK" => corr.rewet_hysteresis_offset_k.as_ref(),
        _ => None,
    }
}

fn solid_getters(ctx: &Ctx, s: &SolidNode) -> ViewBuilder {
    let id = s.id.as_str();
    let mut v = ViewBuilder::new();
    v.num(
        "temperature",
        &ctx.field(
            solid_path(id, "temperature"),
            Some(&s.temperature),
            format!("solid('{id}').temperature"),
        ),
    );
    if let Some(p) = &s.mass {
        v.num(
            "mass",
            &ctx.field(
                solid_path(id, "mass"),
                Some(p),
                format!("solid('{id}').mass"),
            ),
        );
    }
    if let Some(p) = &s.heat_input {
        v.num(
            "heatInput",
            &ctx.field(
                solid_path(id, "heatInput"),
                Some(p),
                format!("solid('{id}').heatInput"),
            ),
        );
    }
    if let Some(pos) = &s.position {
        let pv = position_view(
            ctx,
            &|f| solid_path(id, f),
            &|f| format!("solid('{id}').{f}"),
            pos,
        );
        if !pv.is_empty() {
            v.view("position", pv.build());
        }
    }
    v
}

fn branch_of(ctx: &Ctx, accessor: AccessorKind, id: &str) -> Result<usize, ExpressionError> {
    let kind = accessor.name();
    let Some(b) = ctx.index.branch(id) else {
        return Err(eval_err(unknown_reference_text(kind, id, "branch")));
    };
    if accessor
        .component_kind()
        .is_some_and(|k| b.component.kind() != k)
    {
        return Err(eval_err(type_mismatch_text(kind, id, b.component.kind())));
    }
    Ok(ctx.index.branches[id])
}

/// Build the static expression scope. `ctx.resolved` is read through the
/// accessors, so they always see the values of already-resolved dependency
/// fields (evaluation runs in topological order).
fn build_static_scope(ctx: &Ctx) -> Scope {
    let mut scope = Scope::new();

    for (accessor, builder) in [
        (
            AccessorKind::Pipe,
            pipe_getters as fn(&Ctx, &Branch) -> Result<ViewBuilder, ExpressionError>,
        ),
        (AccessorKind::HeatedPipe, heated_pipe_getters),
        (AccessorKind::Bend, bend_getters),
        (AccessorKind::Branch, branch_getters),
    ] {
        let ctx = ctx.clone();
        let name = accessor.name();
        scope.set(
            name,
            Value::func(move |args| {
                let id = id_arg(args, name)?;
                let i = branch_of(&ctx, accessor, &id)?;
                Ok(builder(&ctx, &ctx.index.config.branches[i])?.build())
            }),
        );
    }
    {
        let ctx = ctx.clone();
        scope.set(
            "node",
            Value::func(move |args| {
                let id = id_arg(args, "node")?;
                let n = ctx
                    .index
                    .node(&id)
                    .ok_or_else(|| eval_err(unknown_reference_text("node", &id, "fluid node")))?;
                Ok(node_getters(&ctx, n).build())
            }),
        );
    }
    {
        let ctx = ctx.clone();
        scope.set(
            "conductor",
            Value::func(move |args| {
                let id = id_arg(args, "conductor")?;
                let c = ctx.index.conductor(&id).ok_or_else(|| {
                    eval_err(unknown_reference_text("conductor", &id, "conductor"))
                })?;
                Ok(conductor_getters(&ctx, c).build())
            }),
        );
    }
    {
        let ctx = ctx.clone();
        scope.set(
            "solid",
            Value::func(move |args| {
                let id = id_arg(args, "solid")?;
                let s = ctx
                    .index
                    .solid(&id)
                    .ok_or_else(|| eval_err(unknown_reference_text("solid", &id, "solid node")))?;
                Ok(solid_getters(&ctx, s).build())
            }),
        );
    }
    {
        let ctx = ctx.clone();
        scope.set(
            "reg",
            Value::func(move |args| {
                let key = id_arg(args, "reg")?;
                // INITIAL registers only: logic-rule writes during a solve are
                // not visible to static bindings.
                ctx.index
                    .register(&key)
                    .map(Value::Number)
                    .ok_or_else(|| eval_err(unknown_reference_text("reg", &key, "register")))
            }),
        );
    }
    scope.set(
        "circleArea",
        Value::func(|args| {
            Ok(Value::Number(circle_area_of(num_arg(
                args,
                0,
                "circleArea",
            )?)))
        }),
    );
    scope.set(
        "circleDiameter",
        Value::func(|args| {
            Ok(Value::Number(
                ((4.0 * num_arg(args, 0, "circleDiameter")?) / std::f64::consts::PI).sqrt(),
            ))
        }),
    );
    scope.set(
        "cylinderVolume",
        Value::func(|args| {
            Ok(Value::Number(
                num_arg(args, 0, "cylinderVolume")?
                    * circle_area_of(num_arg(args, 1, "cylinderVolume")?),
            ))
        }),
    );
    scope.set(
        "cylinderArea",
        Value::func(|args| {
            let d = num_arg(args, 1, "cylinderArea")?;
            let l = num_arg(args, 0, "cylinderArea")?;
            Ok(Value::Number(std::f64::consts::PI * d * l))
        }),
    );
    scope
}

/* ------------------------------------------------------------------ */
/* Static expression analysis (dependencies + early errors)            */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccessorKind {
    Pipe,
    HeatedPipe,
    Bend,
    Branch,
    Node,
    Conductor,
    Solid,
}

impl AccessorKind {
    fn name(self) -> &'static str {
        match self {
            AccessorKind::Pipe => "pipe",
            AccessorKind::HeatedPipe => "heatedPipe",
            AccessorKind::Bend => "bend",
            AccessorKind::Branch => "branch",
            AccessorKind::Node => "node",
            AccessorKind::Conductor => "conductor",
            AccessorKind::Solid => "solid",
        }
    }

    /// The component kind a typed branch accessor requires; `None` for the
    /// generic `branch(...)` accessor and the non-branch accessors.
    fn component_kind(self) -> Option<ComponentKind> {
        match self {
            AccessorKind::Pipe => Some(ComponentKind::Pipe),
            AccessorKind::HeatedPipe => Some(ComponentKind::HeatedPipe),
            AccessorKind::Bend => Some(ComponentKind::Bend),
            AccessorKind::Branch
            | AccessorKind::Node
            | AccessorKind::Conductor
            | AccessorKind::Solid => None,
        }
    }

    /// `None` for `reg` and every non-accessor name.
    fn from_name(name: &str) -> Option<AccessorKind> {
        Some(match name {
            "pipe" => AccessorKind::Pipe,
            "heatedPipe" => AccessorKind::HeatedPipe,
            "bend" => AccessorKind::Bend,
            "branch" => AccessorKind::Branch,
            "node" => AccessorKind::Node,
            "conductor" => AccessorKind::Conductor,
            "solid" => AccessorKind::Solid,
            _ => return None,
        })
    }
}

/// True for every accessor name including `reg`.
fn is_accessor_name(name: &str) -> bool {
    name == "reg" || AccessorKind::from_name(name).is_some()
}

type PropTable = &'static [(&'static str, &'static [&'static str])];

/// Which bindable component fields a pipe/heatedPipe/bend property reads
/// (derived properties map to their base fields). Only fields that are
/// themselves formula-bound produce dependency edges.
const PIPE_PROP_FIELDS: PropTable = &[
    ("length", &["length"]),
    ("diameter", &["diameter"]),
    ("roughness", &["roughness"]),
    ("elevationChange", &["elevationChange"]),
    ("area", &["diameter"]),
    ("volume", &["length", "diameter"]),
    ("surfaceArea", &["length", "diameter"]),
];
const HEATED_PIPE_PROP_FIELDS: PropTable = &[
    ("length", &["length"]),
    ("diameter", &["diameter"]),
    ("roughness", &["roughness"]),
    ("elevationChange", &["elevationChange"]),
    ("area", &["diameter"]),
    ("volume", &["length", "diameter"]),
    ("surfaceArea", &["length", "diameter"]),
    ("ua", &["ua"]),
    ("wallTemperature", &["wallTemperature"]),
];
const BEND_PROP_FIELDS: PropTable = &[
    ("diameter", &["diameter"]),
    ("angle", &[]),
    ("rOverD", &["rOverD"]),
    ("roughness", &["roughness"]),
    ("area", &["diameter"]),
];
const NODE_PROP_FIELDS: PropTable = &[
    ("pressure", &["pressure"]),
    ("temperature", &["temperature"]),
    ("heatInput", &["heatInput"]),
    ("volume", &["volume"]),
    ("z", &["position.z"]),
];
const SOLID_PROPS: [&str; 3] = ["mass", "temperature", "heatInput"];
const CONDUCTION_PROP_FIELDS: PropTable =
    &[("k", &[]), ("area", &["area"]), ("length", &["length"])];
const CONVECTION_PROP_FIELDS: PropTable = &[("h", &["h"]), ("area", &["area"])];
const RADIATION_PROP_FIELDS: PropTable = &[
    ("emissivity", &["emissivity"]),
    ("area", &["area"]),
    ("viewFactor", &["viewFactor"]),
];
const HEAT_PIPE_PROP_FIELDS: PropTable = &[
    ("evaporatorLength", &["evaporatorLength"]),
    ("adiabaticLength", &["adiabaticLength"]),
    ("condenserLength", &["condenserLength"]),
    ("outerDiameter", &["outerDiameter"]),
    ("wallThickness", &["wallThickness"]),
    ("wallConductivity", &["wallConductivity"]),
    ("wickThickness", &["wickThickness"]),
    ("meshNumber", &["meshNumber"]),
    ("wireDiameter", &["wireDiameter"]),
    ("particleDiameter", &["particleDiameter"]),
    ("porosity", &["porosity"]),
    ("permeability", &["permeability"]),
    ("poreRadius", &["poreRadius"]),
    ("wickSolidConductivity", &["wickSolidConductivity"]),
    ("wickEffectiveConductivity", &["wickEffectiveConductivity"]),
    ("tiltAngle", &["tiltAngle"]),
    ("nucleationRadius", &["nucleationRadius"]),
    ("count", &["count"]),
];
const THERMOELECTRIC_PROP_FIELDS: PropTable = &[
    ("seebeck", &["seebeck"]),
    ("resistance", &["resistance"]),
    ("conductance", &["conductance"]),
    ("imax", &["imax"]),
    ("vmax", &["vmax"]),
    ("deltaTmax", &["deltaTmax"]),
    ("ratedHotTemperature", &["ratedHotTemperature"]),
    ("current", &["current"]),
    ("count", &["count"]),
];
const CORRELATION_PROPS: PropTable = &[
    ("diameter", &["correlation.diameter"]),
    ("flowArea", &["correlation.flowArea"]),
    ("axialPosition", &["correlation.axialPosition"]),
    ("inletLiquidReynolds", &["correlation.inletLiquidReynolds"]),
    ("segmentLength", &["correlation.segmentLength"]),
    ("frontEnergyFactor", &["correlation.frontEnergyFactor"]),
    (
        "rewetHysteresisOffsetK",
        &["correlation.rewetHysteresisOffsetK"],
    ),
];

fn prop_fields(table: PropTable, prop: &str) -> Option<&'static [&'static str]> {
    table.iter().find(|(k, _)| *k == prop).map(|(_, v)| *v)
}

struct AnalysisResult {
    /// Field paths this expression reads (only BOUND ones become edges).
    deps: IndexSet<String>,
    errors: Vec<BindingError>,
}

type CallParts<'a> = (AccessorKind, &'a [ExprNode], Vec<String>);

/// Peel a property chain (`pipe('a').volume`,
/// `conductor('c').correlation.diameter`) down to its accessor call. Returns
/// `None` when the chain is not rooted at a model accessor.
fn peel_accessor_chain(node: &ExprNode) -> Option<CallParts<'_>> {
    let mut props: Vec<String> = Vec::new();
    let mut cur = node;
    while let ExprNode::Prop { object, name } = cur {
        props.insert(0, name.clone());
        cur = object;
    }
    if let ExprNode::Call { callee, args } = cur
        && let ExprNode::Ident(name) = &**callee
        && let Some(kind) = AccessorKind::from_name(name)
    {
        return Some((kind, args, props));
    }
    None
}

fn analyze_expression(ast: &ExprNode, path: &str, index: &ModelIndex) -> AnalysisResult {
    let mut analyzer = Analyzer {
        path,
        index,
        deps: IndexSet::new(),
        errors: Vec::new(),
    };
    analyzer.visit(ast);
    AnalysisResult {
        deps: analyzer.deps,
        errors: analyzer.errors,
    }
}

struct Analyzer<'a> {
    path: &'a str,
    index: &'a ModelIndex,
    deps: IndexSet<String>,
    errors: Vec<BindingError>,
}

impl Analyzer<'_> {
    fn fail(&mut self, msg: String) {
        self.errors.push(BindingError::Expression {
            path: self.path.to_string(),
            message: msg,
        });
    }

    fn unknown_reference(&mut self, accessor: &'static str, id: &str, what: &'static str) {
        self.errors.push(BindingError::UnknownReference {
            path: self.path.to_string(),
            accessor,
            id: id.to_string(),
            what,
        });
    }

    /// The single argument of an accessor call must be a string literal id.
    fn literal_id_arg(&mut self, args: &[ExprNode], kind: &str) -> Option<String> {
        match args {
            [ExprNode::Str(s)] => Some(s.clone()),
            _ => {
                self.fail(format!(
                    "{kind}(...) requires exactly one string-literal id argument"
                ));
                None
            }
        }
    }

    fn handle_accessor(&mut self, kind: AccessorKind, id: &str, props: &[String]) {
        let kname = kind.name();
        let index = self.index;
        match kind {
            AccessorKind::Pipe | AccessorKind::HeatedPipe | AccessorKind::Bend => {
                let Some(b) = index.branch(id) else {
                    return self.unknown_reference(kname, id, "branch");
                };
                if kind.component_kind() != Some(b.component.kind()) {
                    return self.fail(type_mismatch_text(kname, id, b.component.kind()));
                }
                let Some(prop) = props.first() else {
                    return; // bare object: evaluation requires a number
                };
                let table = match kind {
                    AccessorKind::Pipe => PIPE_PROP_FIELDS,
                    AccessorKind::HeatedPipe => HEATED_PIPE_PROP_FIELDS,
                    _ => BEND_PROP_FIELDS,
                };
                match prop_fields(table, prop) {
                    Some(fields) if props.len() == 1 => {
                        for f in fields {
                            self.deps.insert(branch_path(id, f));
                        }
                    }
                    _ => self.fail(format!(
                        "{kname}('{id}') has no static property '{}'",
                        props.join(".")
                    )),
                }
            }
            AccessorKind::Branch => {
                let Some(b) = index.branch(id) else {
                    return self.unknown_reference("branch", id, "branch");
                };
                let Some(prop) = props.first() else {
                    return;
                };
                let stored = b.component.stored_fields();
                let field = stored.iter().find(|(key, _)| key == prop);
                let (true, Some((_, value))) = (props.len() == 1, field) else {
                    return self.fail(format!(
                        "branch('{id}') has no static property '{}'",
                        props.join(".")
                    ));
                };
                if matches!(value, ComponentFieldValue::Number(_)) {
                    return;
                }
                if matches!(value, ComponentFieldValue::Expression(_))
                    && b.component
                        .kind()
                        .bindable_fields()
                        .contains(&prop.as_str())
                {
                    self.deps.insert(branch_path(id, prop));
                    return;
                }
                self.fail(format!(
                    "branch('{id}').{prop} is not a static numeric property"
                ));
            }
            AccessorKind::Node => {
                if index.node(id).is_none() {
                    return self.unknown_reference("node", id, "fluid node");
                }
                let Some(prop) = props.first() else {
                    return;
                };
                if prop == "position" {
                    let axis = props.get(1).map(String::as_str);
                    if props.len() != 2 || !matches!(axis, Some("x" | "y" | "z")) {
                        return self.fail(format!(
                            "node('{id}').position has no static property '{}'",
                            props[1..].join(".")
                        ));
                    }
                    self.deps
                        .insert(node_path(id, &format!("position.{}", props[1])));
                    return;
                }
                match prop_fields(NODE_PROP_FIELDS, prop) {
                    Some(fields) if props.len() == 1 => {
                        for f in fields {
                            self.deps.insert(node_path(id, f));
                        }
                    }
                    _ => self.fail(format!(
                        "node('{id}') has no static property '{}'",
                        props.join(".")
                    )),
                }
            }
            AccessorKind::Conductor => {
                let Some(c) = index.conductor(id) else {
                    return self.unknown_reference("conductor", id, "conductor");
                };
                let Some(prop) = props.first() else {
                    return;
                };
                if prop == "correlation" {
                    let ConductorType::Convection { correlation, .. } = &c.spec else {
                        return self.fail(format!(
                            "conductor('{id}') ({}) has no correlation block",
                            c.spec.kind()
                        ));
                    };
                    let sub = props.get(1).filter(|s| {
                        props.len() == 2 && prop_fields(CORRELATION_PROPS, s).is_some()
                    });
                    let Some(sub) = sub else {
                        return self.fail(format!(
                            "conductor('{id}').correlation has no static property '{}'",
                            props[1..].join(".")
                        ));
                    };
                    let stored = correlation
                        .as_ref()
                        .and_then(|corr| correlation_param(corr, sub));
                    match stored {
                        Some(Param::Value(v)) if v.is_finite() => {}
                        Some(Param::Expr { .. }) => {
                            for field in prop_fields(CORRELATION_PROPS, sub).unwrap_or(&[]) {
                                self.deps.insert(conductor_path(id, field));
                            }
                        }
                        _ => self.fail(format!("conductor('{id}').correlation.{sub} is not set")),
                    }
                    return;
                }
                if props.len() > 1 {
                    return self.fail(format!(
                        "conductor('{id}') has no static property '{}'",
                        props.join(".")
                    ));
                }
                let table = match &c.spec {
                    ConductorType::Conduction { .. } => CONDUCTION_PROP_FIELDS,
                    ConductorType::Convection { .. } => CONVECTION_PROP_FIELDS,
                    ConductorType::Radiation { .. } => RADIATION_PROP_FIELDS,
                    ConductorType::HeatPipe(_) => HEAT_PIPE_PROP_FIELDS,
                    ConductorType::Thermoelectric(_) => THERMOELECTRIC_PROP_FIELDS,
                };
                let Some(fields) = prop_fields(table, prop) else {
                    return self.fail(format!(
                        "conductor('{id}') ({}) has no static property '{prop}'",
                        c.spec.kind()
                    ));
                };
                if prop == "k"
                    && let ConductorType::Conduction { k, .. } = &c.spec
                    && !matches!(k, ConductionK::Property(SolidPropertySpec::Constant(_)))
                {
                    return self.fail(format!(
                        "conductor('{id}').k is not a static number (table/material forms are not bindable)"
                    ));
                }
                for f in fields {
                    self.deps.insert(conductor_path(id, f));
                }
            }
            AccessorKind::Solid => {
                if index.solid(id).is_none() {
                    return self.unknown_reference("solid", id, "solid node");
                }
                let Some(prop) = props.first() else {
                    return;
                };
                if prop == "position" {
                    let axis = props.get(1).map(String::as_str);
                    if props.len() != 2 || !matches!(axis, Some("x" | "y" | "z")) {
                        return self.fail(format!(
                            "solid('{id}').position has no static property '{}'",
                            props[1..].join(".")
                        ));
                    }
                    self.deps
                        .insert(solid_path(id, &format!("position.{}", props[1])));
                    return;
                }
                if props.len() > 1 || !SOLID_PROPS.contains(&prop.as_str()) {
                    return self.fail(format!(
                        "solid('{id}') has no static property '{}'",
                        props.join(".")
                    ));
                }
                self.deps.insert(solid_path(id, prop));
            }
        }
    }

    fn visit(&mut self, n: &ExprNode) {
        // Accessor-rooted property chain: handle as one unit (the chain's own
        // call node is validated for its literal id and not re-descended).
        if let ExprNode::Prop { object, .. } = n {
            if let Some((kind, args, props)) = peel_accessor_chain(n) {
                if let Some(id) = self.literal_id_arg(args, kind.name()) {
                    self.handle_accessor(kind, &id, &props);
                }
                return;
            }
            self.visit(object);
            return;
        }
        if let ExprNode::Call { callee, args } = n {
            if let ExprNode::Ident(name) = &**callee
                && is_accessor_name(name)
            {
                if let Some(id) = self.literal_id_arg(args, name) {
                    if name == "reg" {
                        if self.index.register(&id).is_none() {
                            self.unknown_reference("reg", &id, "register");
                        }
                    } else if let Some(kind) = AccessorKind::from_name(name) {
                        // Bare accessor call (no property read): still
                        // validate the reference now; evaluation reports the
                        // object/number mismatch.
                        self.handle_accessor(kind, &id, &[]);
                    }
                }
                return; // args are string literals — nothing else to descend into
            }
            // Helper/builtin call: descend into callee + arguments.
            self.visit(callee);
            for a in args {
                self.visit(a);
            }
            return;
        }
        match n {
            ExprNode::Unary { arg, .. } => self.visit(arg),
            ExprNode::Binary { left, right, .. } => {
                self.visit(left);
                self.visit(right);
            }
            ExprNode::Cond { cond, then, else_ } => {
                self.visit(cond);
                self.visit(then);
                self.visit(else_);
            }
            _ => {} // num / str / ident
        }
    }
}

/* ------------------------------------------------------------------ */
/* Dependency ordering + cycle detection                               */
/* ------------------------------------------------------------------ */

/// DFS topological order (dependencies first), stable in collection order.
/// On a cycle, returns a readable chain of field paths (a → b → a) covering
/// self-cycles and multi-field cycles alike.
fn topological_order<'a>(
    paths: &[&'a str],
    deps: &HashMap<&'a str, IndexSet<String>>,
) -> Result<Vec<&'a str>, Vec<String>> {
    #[derive(PartialEq)]
    enum State {
        Visiting,
        Done,
    }
    struct Dfs<'a, 'd> {
        deps: &'d HashMap<&'a str, IndexSet<String>>,
        state: HashMap<&'a str, State>,
        order: Vec<&'a str>,
        stack: Vec<String>,
    }
    impl<'a> Dfs<'a, '_> {
        fn visit(&mut self, path: &'a str) -> Option<Vec<String>> {
            self.state.insert(path, State::Visiting);
            self.stack.push(path.to_string());
            if let Some(path_deps) = self.deps.get(path) {
                for dep in path_deps {
                    if dep == path {
                        self.stack.push(dep.clone());
                        return Some(self.chain_from(path));
                    }
                    // `dep` is a bound path, so it is a key of `deps`; look the
                    // borrowed key up to keep the `'a` lifetime.
                    let key = *self.deps.get_key_value(dep.as_str()).map(|(k, _)| k)?;
                    match self.state.get(key) {
                        Some(State::Visiting) => {
                            self.stack.push(dep.clone());
                            return Some(self.chain_from(dep));
                        }
                        None => {
                            if let Some(cycle) = self.visit(key) {
                                return Some(cycle);
                            }
                        }
                        Some(State::Done) => {}
                    }
                }
            }
            self.stack.pop();
            self.state.insert(path, State::Done);
            self.order.push(path);
            None
        }

        fn chain_from(&self, start: &str) -> Vec<String> {
            let at = self.stack.iter().position(|s| s == start).unwrap_or(0);
            self.stack[at..].to_vec()
        }
    }

    let mut dfs = Dfs {
        deps,
        state: HashMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
    };
    for path in paths {
        if !dfs.state.contains_key(path)
            && let Some(cycle) = dfs.visit(path)
        {
            return Err(cycle);
        }
    }
    Ok(dfs.order)
}
