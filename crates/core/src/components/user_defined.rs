use std::any::Any;

use indexmap::IndexMap;

use super::{BranchComponent, ComponentResult, DropContext, SharedFluid};
use crate::dual::Dual;
use crate::usercode::sandbox::{UserComponentDefinition, UserHeatArgs, UserPressureDropArgs};

/// Branch component backed by a compiled user-code definition
/// (`usercode::sandbox`).  Static `params` (metadata defaults merged with
/// per-instance overrides) and the contextual `area` are frozen and passed
/// through on every call.  Non-finite or non-number user outputs are wrapped
/// in `UserCodeError` naming the source and phase.  Scalar-only: no dual
/// support (the solver falls back to the FD Jacobian).
///
/// PURE CALLBACK CONTRACT: `pressure_drop` / `heat` MUST be pure,
/// deterministic functions of their args — same args in, same number out.  The
/// solver invokes these callbacks at interior operating points of its own
/// choosing (Newton iterates, FD Jacobian perturbations, zero-flow
/// linearization), so an impure callback would silently break convergence and
/// reproducibility.  In the Rhai sandbox this holds by construction: script
/// functions cannot see globals, there is no clock or random source, and
/// every call gets a fresh args map.  The factory still compiles a fresh
/// definition per branch (isolation is free and keeps the TypeScript
/// semantics).
#[derive(Debug, Clone)]
pub struct UserDefinedComponent {
    pub definition: UserComponentDefinition,
    pub params: IndexMap<String, f64>,
    pub area: Option<f64>,
    pub source_id: String,
}

impl UserDefinedComponent {
    pub fn new(
        definition: UserComponentDefinition,
        params: Option<&IndexMap<String, f64>>,
        area: Option<f64>,
        source_id: Option<String>,
    ) -> Self {
        let source_id = source_id.unwrap_or_else(|| definition.metadata.name.clone());
        let mut merged = IndexMap::new();
        for p in definition.metadata.params.iter().flatten() {
            merged.insert(p.name.clone(), p.default);
        }
        for (k, v) in params.into_iter().flatten() {
            merged.insert(k.clone(), *v);
        }
        Self {
            definition,
            params: merged,
            area,
            source_id,
        }
    }
}

impl BranchComponent for UserDefinedComponent {
    fn type_name(&self) -> &'static str {
        "userComponent"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        mu: f64,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        let args = UserPressureDropArgs {
            mdot,
            rho,
            mu,
            t: ctx.t.unwrap_or(0.0),
            temperature: ctx.temperature,
            p_from: ctx.p_from,
            p_to: ctx.p_to,
            area: self.area,
            params: &self.params,
            fluid: ctx.fluid,
        };
        Ok(self.definition.pressure_drop(&args, &self.source_id)?)
    }

    fn pressure_drop_dual(
        &self,
        _mdot: Dual,
        _rho: Dual,
        _mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Err(super::ComponentError::NoDualPath("userComponent"))
    }

    fn area(&self) -> Option<f64> {
        self.area
    }

    fn has_branch_heat(&self) -> bool {
        self.definition.has_heat()
    }

    fn branch_heat(
        &self,
        mdot: f64,
        t_up: f64,
        cp: f64,
        fluid: Option<&SharedFluid>,
        p: Option<f64>,
        h: Option<f64>,
    ) -> ComponentResult<f64> {
        let args = UserHeatArgs {
            mdot,
            t_up,
            cp,
            p,
            h,
            area: self.area,
            params: &self.params,
            fluid,
        };
        Ok(self.definition.heat(&args, &self.source_id)?)
    }
}
