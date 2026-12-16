//! Shared convection-correlation data structures: the resolved correlation
//! config, the conductor/context/state shapes the wrapper and dispatcher
//! functions operate on, and the two tuning constants ([`FALLBACK_H_FLOOR`],
//! [`H_RELAX`]) every model path shares.
//!
//! Port of `src/core/correlations/types.ts`.
//!
//! # Port notes
//!
//! * The TypeScript union of "named model with a required `diameter`" and
//!   "`custom` with optional geometry" is one struct here; named models read
//!   the diameter through [`ConvectionCorrelation::named_diameter`] (validation
//!   guarantees it is set and positive; an absent value reads as NaN, exactly
//!   like the TypeScript `corr.diameter!` on `undefined`).
//! * The conductor's `type: { kind: "convection", … }` wrapper is flattened:
//!   a [`CorrelationConductor`] is always a convection conductor.
//! * Shared step-level stores (`DarrHartwigSharedState`, `TtWfSharedState`,
//!   `FluidFrontSharedState`) are plain fields of [`CorrelationCtx`].  Where
//!   the TypeScript mutates them through a shared reference
//!   (`updateDarrHartwigLatches`, `updateTtWfStates`) the Rust functions take
//!   `&mut CorrelationCtx`; evaluation (`evaluate_convection_h`) takes `&`.
//!   The one exception is the compiled-expression cache
//!   ([`CustomExpressionCache`]), which is memoised from inside evaluation and
//!   is therefore internally synchronised and shared by `Arc`.
//! * `ctx.fluidAssignment` is the [`NodeFluidLookup`] seam: the real
//!   `fluid_assignment::FluidAssignment<SharedFluid>` implements it (see the
//!   trait docs); this module does not depend on it.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use indexmap::IndexMap;

use crate::closure_params::ResolvedClosureParams;
use crate::components::SharedFluid;
use crate::dar_hartwig::DhRegime;
use crate::fluid_front::FluidFrontSharedState;
use crate::schema::{self, ConductorType, CorrelationModel, OptParamExt};
use crate::tt_wf::{TtWfState, TtWfWallContext};
use crate::usercode::expression::CompiledExpression;

/// Minimum fallback h when correlation is active and no explicit h is supplied.
pub const FALLBACK_H_FLOOR: f64 = 5.0; // W/m²K

/// Under-relaxation factor for h across outer iterations (documented safety).
pub const H_RELAX: f64 = 0.5;

/// Convection correlation runtime config (RESOLVED numbers — formula
/// bindings are already substituted by `param_bindings`).
///
///  - Named models (`dittusBoelter`/`miropolskii`/`darrHartwig`/`ttWf`):
///    `diameter` is REQUIRED (validation enforces positivity).
///  - `custom`: user h expression (the schema documents the scope).
///    `diameter`/`flow_area` are optional; `expression` is required by
///    validation.  The expression is compiled ONCE per solver context and
///    handed over through [`CorrelationCtx::custom_expressions`] — never inside
///    an iteration loop.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvectionCorrelation {
    pub model: CorrelationModel,
    pub diameter: Option<f64>,
    pub flow_area: Option<f64>,
    /// darrHartwig only: axial coordinate z of this conductor's fluid node,
    /// measured from the pipe inlet \[m\].  Drives the quench-front distance
    /// L = z − z_qf of the IAF buoyancy term (SPEC §3.4).  Required by
    /// validation for darrHartwig; at runtime an absent value degrades to
    /// z = 0 (L hits the 0.05 m front-distance floor and is COUNTED in
    /// diagnostics — loud, never silently extrapolated).  (ttWf also requires
    /// it; see the schema.)
    pub axial_position: Option<f64>,
    /// darrHartwig/ttWf: inlet liquid Reynolds Re_l,in for the actual-quality
    /// closure K = 5.26e−5·Re_l,in + 0.11 \[P1 Table 1\].  One global value per
    /// pipe (SPEC §1 FLAG).  If omitted, the local-G estimate G·D/μ_l,sat(P)
    /// is used (uniform-ṁ pipe assumption — P1's own fitting model imposed a
    /// uniform measured ṁ along the pipe).
    pub inlet_liquid_reynolds: Option<f64>,
    /// ttWf only: axial segment length Δz \[m\] of the subcell wetted-fraction
    /// state (the schema has the full contract).
    pub segment_length: Option<f64>,
    /// ttWf only: C_q, energy-limited front-speed factor, bounds \[0.25, 4\].
    pub front_energy_factor: Option<f64>,
    /// ttWf only: ΔT_h, rewet/dry hysteresis offset \[K\], bounds \[0, 5\].
    pub rewet_hysteresis_offset_k: Option<f64>,
    /// ttWf only, opt-in: gate the dry side by the transported cryogenic
    /// front fraction (docs/fluid-front-transport.md).
    pub fluid_front: bool,
    /// `custom` only: the h expression.
    pub expression: Option<String>,
    /// `custom` only: named constants for `param('name')` / `params.name`.
    pub params: Option<IndexMap<String, f64>>,
}

impl ConvectionCorrelation {
    /// A correlation of `model` with every optional field absent.
    pub fn new(model: CorrelationModel) -> Self {
        ConvectionCorrelation {
            model,
            diameter: None,
            flow_area: None,
            axial_position: None,
            inlet_liquid_reynolds: None,
            segment_length: None,
            front_energy_factor: None,
            rewet_hysteresis_offset_k: None,
            fluid_front: false,
            expression: None,
            params: None,
        }
    }

    /// A named-model correlation (`dittusBoelter`/`miropolskii`/
    /// `darrHartwig`/`ttWf`) with its required diameter.
    pub fn named(model: CorrelationModel, diameter: f64) -> Self {
        ConvectionCorrelation {
            diameter: Some(diameter),
            ..Self::new(model)
        }
    }

    /// A `custom` correlation with the given expression.
    pub fn custom(expression: impl Into<String>) -> Self {
        ConvectionCorrelation {
            expression: Some(expression.into()),
            ..Self::new(CorrelationModel::Custom)
        }
    }

    /// Diameter of a NAMED model.  Validation requires it to be positive; an
    /// absent value yields NaN (the TypeScript `corr.diameter!` on
    /// `undefined`), so a violated validation contract shows up as NaN rather
    /// than a silently substituted number.
    pub fn named_diameter(&self) -> f64 {
        self.diameter.unwrap_or(f64::NAN)
    }

    /// From the persisted correlation of a RESOLVED config.
    ///
    /// # Panics
    ///
    /// On an unresolved formula parameter (see [`schema::Param::resolved`]).
    pub fn from_resolved(c: &schema::Correlation) -> Self {
        ConvectionCorrelation {
            model: c.model,
            diameter: c.diameter.resolved(),
            flow_area: c.flow_area.resolved(),
            axial_position: c.axial_position.resolved(),
            inlet_liquid_reynolds: c.inlet_liquid_reynolds.resolved(),
            segment_length: c.segment_length.resolved(),
            front_energy_factor: c.front_energy_factor.resolved(),
            rewet_hysteresis_offset_k: c.rewet_hysteresis_offset_k.resolved(),
            fluid_front: c.fluid_front == Some(true),
            expression: c.expression.clone(),
            params: c.params.clone(),
        }
    }
}

/// A convection conductor as the correlation layer sees it
/// (`CorrelationConductor`, with the `type.kind === "convection"` wrapper
/// flattened).
#[derive(Debug, Clone, PartialEq)]
pub struct CorrelationConductor {
    pub id: String,
    pub from: String,
    pub to: String,
    /// Literal h \[W/m²K\]; with a correlation it is the fallback floor.
    pub h: Option<f64>,
    /// Heat-transfer area \[m²\].
    pub area: f64,
    pub correlation: Option<ConvectionCorrelation>,
}

impl CorrelationConductor {
    pub fn new(id: &str, from: &str, to: &str, area: f64) -> Self {
        CorrelationConductor {
            id: id.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            h: None,
            area,
            correlation: None,
        }
    }

    pub fn with_correlation(mut self, correlation: ConvectionCorrelation) -> Self {
        self.correlation = Some(correlation);
        self
    }

    pub fn with_h(mut self, h: f64) -> Self {
        self.h = Some(h);
        self
    }

    /// `None` for a non-convection conductor.  Requires a RESOLVED conductor
    /// (panics on a formula parameter, see [`schema::Param::resolved`]).
    pub fn from_resolved(c: &schema::Conductor) -> Option<Self> {
        match &c.spec {
            ConductorType::Convection {
                h,
                area,
                correlation,
            } => Some(CorrelationConductor {
                id: c.id.to_string(),
                from: c.from.to_string(),
                to: c.to.to_string(),
                h: h.resolved(),
                area: area.resolved(),
                correlation: correlation
                    .as_ref()
                    .map(ConvectionCorrelation::from_resolved),
            }),
            _ => None,
        }
    }
}

/// Rewet-hysteresis latch of one darrHartwig conductor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DhLatchEntry {
    pub rewet_latched: bool,
}

/// Shared step-level state for the darrHartwig model (SPEC §7.4).  The latch
/// map is FROZEN within a time step (read-only inside solves/Newton) and
/// updated only at step acceptance via `update_darr_hartwig_latches` — a latch
/// flipping mid-Newton would create exactly the limit-cycle nonsmoothness
/// documented in docs/solver-convergence.md.  `axial_position` is immutable
/// per solve (config geometry).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DarrHartwigSharedState {
    pub latch: IndexMap<String, DhLatchEntry>,
    pub axial_position: IndexMap<String, f64>,
}

/// Area-dominant regime label of the TT-WF two-side flux map (`dryRegime` is
/// FB|SP, `wetRegime` DB|NB|TB|FB).
pub type TtWfRegimeLabel = DhRegime;

/// Per-conductor accepted-step snapshot for transient-result recording
/// (one entry per recorded time, aligned 1:1 with the transient times).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TtWfStepSnapshot {
    pub f_wet: f64,
    pub rewet_latched: bool,
    /// Label of the area-dominant side at the COMMITTED fWet (≥ 0.5 ⇒ wet).
    pub regime: TtWfRegimeLabel,
}

/// Owned wall energy context of a ttWf conductor (the TypeScript
/// `TtWfWallContext`; the borrowed [`TtWfWallContext`] of the pure model
/// cannot live in a shared store).
#[derive(Clone)]
pub struct TtWfWall {
    /// Wall mass per axial length m′_wall \[kg/m\].
    pub mass_per_length: f64,
    /// Solid enthalpy integral H_s(T) \[J/kg\] (only differences are used).
    pub enthalpy: Arc<dyn Fn(f64) -> f64 + Send + Sync>,
}

impl TtWfWall {
    pub fn new(
        mass_per_length: f64,
        enthalpy: impl Fn(f64) -> f64 + Send + Sync + 'static,
    ) -> Self {
        TtWfWall {
            mass_per_length,
            enthalpy: Arc::new(enthalpy),
        }
    }

    /// Constant specific heat: `H_s(T) = cp·T`.
    pub fn constant_cp(mass_per_length: f64, cp: f64) -> Self {
        Self::new(mass_per_length, move |t| cp * t)
    }

    /// Borrow as the pure model's wall context.
    pub fn as_context(&self) -> TtWfWallContext<'_> {
        TtWfWallContext {
            mass_per_length: self.mass_per_length,
            enthalpy: &*self.enthalpy,
        }
    }
}

impl fmt::Debug for TtWfWall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TtWfWall")
            .field("mass_per_length", &self.mass_per_length)
            .finish_non_exhaustive()
    }
}

/// Shared step-level state for the ttWf model — the SAME lifecycle discipline
/// as [`DarrHartwigSharedState`] (docs/solver-convergence.md is the standing
/// warning): `state` (accepted fWet/rewet latch per conductor id) is FROZEN
/// within a time step — read-only inside solves/Newton/rejected adaptive
/// trials — and advanced ONLY by `update_tt_wf_states` at step acceptance (or
/// t = 0 initialization).  `axial_position` and `wall` are immutable per solve
/// (config geometry / wall material).  `last_snapshot` is diagnostics-only
/// bookkeeping (the previous committed snapshot, reused if a commit evaluation
/// fails).
#[derive(Debug, Clone, Default)]
pub struct TtWfSharedState {
    pub state: IndexMap<String, TtWfState>,
    pub axial_position: IndexMap<String, f64>,
    pub wall: IndexMap<String, TtWfWall>,
    pub last_snapshot: IndexMap<String, TtWfStepSnapshot>,
}

/// Compiled `custom`-model h expressions, keyed by conductor id.  Compiled
/// ONCE in `build_solver_context` and shared BY REFERENCE (an `Arc`, same
/// discipline as the darrHartwig/ttWf step-level stores): the h-map refresh
/// path never re-parses user source.  Direct callers that build a
/// [`CorrelationCtx`] by hand may omit it — the custom branch then compiles on
/// first use and memoises into the cache when one is present.
#[derive(Debug, Default)]
pub struct CustomExpressionCache(RwLock<HashMap<String, Arc<CompiledExpression>>>);

impl CustomExpressionCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, conductor_id: &str) -> Option<Arc<CompiledExpression>> {
        self.0.read().ok()?.get(conductor_id).cloned()
    }

    pub fn insert(&self, conductor_id: &str, compiled: Arc<CompiledExpression>) {
        if let Ok(mut m) = self.0.write() {
            m.insert(conductor_id.to_string(), compiled);
        }
    }

    pub fn len(&self) -> usize {
        self.0.read().map(|m| m.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Per-node fluid lookup (`ctx.fluidAssignment`).  `None` means "no override:
/// use [`CorrelationCtx::fluid`]".  `fluid_assignment::FluidAssignment<SharedFluid>`
/// implements this with `self.node(id).ok()`; the impl lives next to
/// `FluidAssignment` so this module carries no dependency on it.
pub trait NodeFluidLookup: Send + Sync + fmt::Debug {
    fn node_fluid(&self, node_id: &str) -> Option<&SharedFluid>;
}

/// A plain node-id → fluid map implementing [`NodeFluidLookup`].
#[derive(Debug, Clone, Default)]
pub struct NodeFluidMap(pub HashMap<String, SharedFluid>);

impl NodeFluidLookup for NodeFluidMap {
    fn node_fluid(&self, node_id: &str) -> Option<&SharedFluid> {
        self.0.get(node_id)
    }
}

/// A branch as the correlation layer sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrelationBranch {
    pub id: String,
    pub from: String,
    pub to: String,
}

impl CorrelationBranch {
    pub fn new(id: &str, from: &str, to: &str) -> Self {
        CorrelationBranch {
            id: id.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrelationNodeKind {
    Internal,
    Boundary,
}

#[derive(Debug, Clone)]
pub struct CorrelationCtx {
    pub fluid: SharedFluid,
    /// Per-node fluid lookup. When absent, evaluations use `fluid`.
    pub fluid_assignment: Option<Arc<dyn NodeFluidLookup>>,
    /// True when ANY fluid in the network is a real fluid (mirrors
    /// `SolverContext.is_real_fluid`).  A cheap bail-out only — correlation
    /// evaluation dispatches per conductor on the capabilities of the resolved
    /// fluid, so mixed-EOS networks skip analytic nodes cleanly.
    pub is_real_fluid: bool,
    pub branches: Vec<CorrelationBranch>,
    /// Node ids → kind (the fluid node of a conductor is the endpoint in this
    /// map; the other is a solid node).
    pub node_map: HashMap<String, CorrelationNodeKind>,
    /// Resolved closure constants.  `None` ⇒ the published defaults —
    /// bit-identical to the pre-ClosureParams hardcoded behaviour.
    pub closure_params: Option<ResolvedClosureParams>,
    /// Present iff the network contains at least one darrHartwig conductor.
    pub dar_hartwig: Option<DarrHartwigSharedState>,
    /// Present iff the network contains at least one ttWf conductor.
    pub tt_wf: Option<TtWfSharedState>,
    /// Present iff at least one ttWf conductor opts into the fluid-front model
    /// (`correlation.fluid_front`).  Holds the ACCEPTED cryogenic front
    /// fraction a per internal node — read-only here (frozen mid-step);
    /// mutated only by `update_fluid_front_states` at accepted step boundaries.
    pub fluid_front: Option<FluidFrontSharedState>,
    pub custom_expressions: Option<Arc<CustomExpressionCache>>,
}

impl CorrelationCtx {
    /// A context with every optional store absent.
    pub fn new(
        fluid: SharedFluid,
        is_real_fluid: bool,
        branches: Vec<CorrelationBranch>,
        nodes: impl IntoIterator<Item = (String, CorrelationNodeKind)>,
    ) -> Self {
        CorrelationCtx {
            fluid,
            fluid_assignment: None,
            is_real_fluid,
            branches,
            node_map: nodes.into_iter().collect(),
            closure_params: None,
            dar_hartwig: None,
            tt_wf: None,
            fluid_front: None,
            custom_expressions: None,
        }
    }

    pub fn n_branch(&self) -> usize {
        self.branches.len()
    }
}

#[derive(Debug, Clone, Default)]
pub struct CorrelationState {
    pub node_p: HashMap<String, f64>,
    pub node_t: HashMap<String, f64>,
    pub node_h: Option<HashMap<String, f64>>,
    pub node_quality: Option<HashMap<String, Option<f64>>>,
    pub node_phase: Option<HashMap<String, Option<String>>>,
    pub node_mu: Option<HashMap<String, f64>>,
    pub mdots: Vec<f64>,
    /// Wall (solid-node) temperatures, keyed by solid node id.  Required by
    /// the darrHartwig and ttWf models (their regime maps are driven by
    /// T_wall); the other models behave exactly as before whether or not it is
    /// present.
    pub solid_t: Option<HashMap<String, f64>>,
}
