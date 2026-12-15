//! CUSTOM correlation model — user h expression (safe expression language).
//! Port of `correlations/customCorrelation.ts`.

use std::f64::consts::PI;
use std::sync::Arc;

use web_time::Instant;

use super::mass_flux::{conductor_fluid, mass_flux_at_node};
use super::types::{
    ConvectionCorrelation, CorrelationConductor, CorrelationCtx, CorrelationState, FALLBACK_H_FLOOR,
};
use crate::fluids::FluidResult;
use crate::perf::{perf_enabled, record_custom_h};
use crate::usercode::expression::{
    CompiledExpression, ExpressionError, Scope, Value, compile_expression,
};

/// Every identifier the custom-h scope can expose — exactly the names
/// [`evaluate_custom_correlation_h`] puts in `scope` below (fluid-dependent
/// ones only when the fluid model and geometry supply them).  Exported because
/// the UI needs the same list to tell a RUNTIME h equation (evaluated per step
/// from this local scope) from a STATIC parameter binding over the model
/// scope, and to document the scope in the property panel.
pub const CUSTOM_H_SCOPE_IDENTIFIERS: [&str; 17] = [
    "t", "Tf", "Tw", "P", "G", "D", "area", "flowArea", "rho", "mu", "k", "cp", "Pr", "Re",
    "quality", "param", "params",
];

/// Evaluate a 'custom'-model h expression.  NEVER panics into the solver and
/// never returns a non-finite value: a compile/evaluate failure, a missing
/// scope quantity the expression needs, or a non-finite result all come back
/// as the conductor's fallback (literal h when configured, else
/// [`FALLBACK_H_FLOOR`]) — the same contract the named models follow for
/// property failures.  (A finite-but-low result is NOT clamped here: the
/// shared floor clamp + under-relaxation in `evaluate_convection_h` handle it,
/// so custom h is reported and counted exactly like a named model.)
///
/// Scope (all values SI; fluid-dependent identifiers are present ONLY when
/// the fluid model / state carries them — an expression that reads an absent
/// identifier fails to evaluate and falls back, which validation cannot
/// pre-judge because it deliberately does no static identifier inference):
///
/// | name | meaning |
/// | ---- | ------- |
/// | `t` | solve time \[s\] (0 for steady; the step target time at refresh) |
/// | `Tf` | fluid-node bulk temperature \[K\] (state, else 300) |
/// | `Tw` | wall (non-fluid endpoint) temperature \[K\] — when known |
/// | `P` | fluid-node pressure \[Pa\] (state, else 1e5) |
/// | `G` | mass flux ½·Σ\|ṁ\|/flowArea \[kg/m²·s\] — when a flow area is known |
/// | `D` | characteristic diameter \[m\] — when configured (or derived from flowArea by circle equivalence) |
/// | `flowArea` | flow area \[m²\] — when configured (or derived from D) |
/// | `area` | conductor heat-transfer area \[m²\] |
/// | `rho`, `mu`, `k`, `cp` | fluid properties at the node state (`k` only for real fluids — legacy models carry no conductivity, exactly the dittusBoelter limitation) |
/// | `Pr` | cp·mu/k — when k > 0 is available |
/// | `Re` | G·D/mu — when G, D and mu > 0 are available |
/// | `quality` | equilibrium quality — real-fluid two-phase only |
/// | `param('name')`, `params.name` | `correlation.params` constants |
///
/// plus the expression builtins (min/max/sqrt/…/pi).
pub fn evaluate_custom_correlation_h(
    cond: &CorrelationConductor,
    corr: &ConvectionCorrelation,
    ctx: &CorrelationCtx,
    state: &CorrelationState,
    fluid_node_id: &str,
    t: Option<f64>,
) -> f64 {
    if !perf_enabled() {
        return evaluate_custom_h(cond, corr, ctx, state, fluid_node_id, t);
    }
    let start = Instant::now();
    let h = evaluate_custom_h(cond, corr, ctx, state, fluid_node_id, t);
    record_custom_h(start.elapsed().as_secs_f64() * 1000.0);
    h
}

/// Fluid properties of the node state; a failure of ANY property call leaves
/// all of them absent (the TypeScript assigns inside one `try`).
#[derive(Default)]
struct CustomFluidProps {
    mu: Option<f64>,
    k: Option<f64>,
    cp: Option<f64>,
    rho: Option<f64>,
    quality: Option<f64>,
}

fn custom_fluid_props(
    ctx: &CorrelationCtx,
    state: &CorrelationState,
    fluid_node_id: &str,
    p: f64,
    tf: f64,
) -> FluidResult<CustomFluidProps> {
    // Same access + fallback policy as the named models (dittusBoelter):
    // node-enthalpy state when carried, else the P,T path.
    let cf = conductor_fluid(ctx, fluid_node_id);
    if cf.capabilities().enthalpy_state {
        let fluid = cf;
        let h_node = state
            .node_h
            .as_ref()
            .and_then(|m| m.get(fluid_node_id))
            .copied();
        if let Some(h_node) = h_node {
            let (c_p, c_h) = fluid.clamp_to_valid_ph(p, h_node);
            let ph = fluid.state_ph(c_p, c_h)?;
            Ok(CustomFluidProps {
                mu: Some(ph.mu),
                k: ph.k,
                cp: ph.cp,
                rho: Some(ph.rho),
                quality: ph.quality,
            })
        } else {
            // One PT evaluation serves μ, cp, ρ and the h that locates k on
            // the (P, h) path.
            let pt = fluid.state_pt(p, tf)?;
            let k = fluid.state_ph(p, pt.h)?.k;
            Ok(CustomFluidProps {
                mu: Some(pt.mu),
                k,
                cp: Some(pt.cp),
                rho: Some(pt.rho),
                quality: None,
            })
        }
    } else {
        // Analytic (P–T) fluid models carry no thermal conductivity (the documented
        // dittusBoelter limitation) — k (and hence Pr) stay absent.
        let pt = cf.state_pt(p, tf)?;
        Ok(CustomFluidProps {
            mu: Some(pt.mu),
            rho: Some(pt.rho),
            cp: Some(pt.cp),
            k: None,
            quality: None,
        })
    }
}

fn evaluate_custom_h(
    cond: &CorrelationConductor,
    corr: &ConvectionCorrelation,
    ctx: &CorrelationCtx,
    state: &CorrelationState,
    fluid_node_id: &str,
    t: Option<f64>,
) -> f64 {
    let fallback_h = cond.h.unwrap_or(FALLBACK_H_FLOOR);

    // Compiled once per solver context (build_solver_context).  A hand-built
    // CorrelationCtx without the cache compiles on first use and memoises
    // into the cache when one is present — it is shared by reference from the
    // solver context, so the h-map refresh path never re-parses source.
    let compiled: Arc<CompiledExpression> = match ctx
        .custom_expressions
        .as_ref()
        .and_then(|c| c.get(&cond.id))
    {
        Some(c) => c,
        None => {
            let Some(source) = corr.expression.as_deref() else {
                return fallback_h;
            };
            // validate reports parse errors; never fail loudly here
            let Ok(c) = compile_expression(source) else {
                return fallback_h;
            };
            let c = Arc::new(c);
            if let Some(cache) = &ctx.custom_expressions {
                cache.insert(&cond.id, c.clone());
            }
            c
        }
    };

    let p = state.node_p.get(fluid_node_id).copied().unwrap_or(1e5);
    let tf = state.node_t.get(fluid_node_id).copied().unwrap_or(300.0);
    let mut scope = Scope::new();
    scope.set("t", t.unwrap_or(0.0));
    scope.set("Tf", tf);
    scope.set("P", p);
    scope.set("area", cond.area);
    let wall_node_id = if fluid_node_id == cond.from {
        &cond.to
    } else {
        &cond.from
    };
    if let Some(tw) = state
        .solid_t
        .as_ref()
        .and_then(|m| m.get(wall_node_id))
        .copied()
    {
        scope.set("Tw", tw);
    }

    // Geometry (both OPTIONAL for custom): derive one from the other by the
    // same circle-equivalence convention the named models use for the
    // flowArea default.
    let d = corr
        .diameter
        .or_else(|| corr.flow_area.map(|a| ((4.0 * a) / PI).sqrt()));
    let flow_area = corr
        .flow_area
        .or_else(|| corr.diameter.map(|d| (PI / 4.0) * d * d));
    let mut g_val: Option<f64> = None;
    if let Some(d) = d {
        scope.set("D", d);
    }
    if let Some(fa) = flow_area {
        scope.set("flowArea", fa);
        let g = mass_flux_at_node(fluid_node_id, &ctx.branches, &state.mdots) / fa;
        scope.set("G", g);
        g_val = Some(g);
    }

    // Named constants: param('name') and params.name (own properties only).
    let params = corr.params.clone().unwrap_or_default();
    let mut params_scope = Scope::new();
    for (name, v) in &params {
        params_scope.set(name.as_str(), *v);
    }
    scope.set("params", params_scope.into_value());
    let param_lookup = params;
    scope.set(
        "param",
        Value::func(move |args: &[Value]| {
            let Some(Value::String(name)) = args.first() else {
                return Err(ExpressionError::evaluate(
                    "param(...) requires a string-literal name",
                ));
            };
            match param_lookup.get(&**name) {
                Some(v) => Ok(Value::Number(*v)),
                None => Err(ExpressionError::evaluate(format!(
                    "param('{name}') references unknown param '{name}'"
                ))),
            }
        }),
    );

    // Fluid/state properties: a property failure leaves the fluid-dependent
    // identifiers absent (an expression needing them fails over below).
    if let Ok(props) = custom_fluid_props(ctx, state, fluid_node_id, p, tf) {
        let mut mu_v = None;
        let mut k_v = None;
        let mut cp_v = None;
        if let Some(mu) = props.mu.filter(|v| v.is_finite()) {
            scope.set("mu", mu);
            mu_v = Some(mu);
        }
        if let Some(k) = props.k.filter(|v| v.is_finite()) {
            scope.set("k", k);
            k_v = Some(k);
        }
        if let Some(cp) = props.cp.filter(|v| v.is_finite()) {
            scope.set("cp", cp);
            cp_v = Some(cp);
        }
        if let Some(rho) = props.rho.filter(|v| v.is_finite()) {
            scope.set("rho", rho);
        }
        if let Some(q) = props.quality.filter(|v| v.is_finite()) {
            scope.set("quality", q);
        }
        if let (Some(mu), Some(cp), Some(k)) = (mu_v, cp_v, k_v)
            && k > 0.0
        {
            scope.set("Pr", (cp * mu) / k);
        }
        if let (Some(g), Some(d), Some(mu)) = (g_val, d, mu_v)
            && mu > 0.0
        {
            scope.set("Re", (g * d) / mu);
        }
    }

    // unknown identifier / wrong-typed read / non-numeric result → fallback
    match compiled.evaluate_number(&scope) {
        Ok(h) if h.is_finite() => h,
        _ => fallback_h,
    }
}
