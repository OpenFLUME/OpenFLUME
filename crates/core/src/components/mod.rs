//! Branch (fluid-pipe) component models.
//!
//! Each component implements [`BranchComponent`]: a pressure drop `ΔP(ṁ, ρ, μ,
//! …)` evaluated for plain numbers and, where the component supports it, for
//! forward-mode [`Dual`]s, plus optional heat exchange, stateful time
//! integration and geometry accessors. One module per component:
//!
//! | module                 | component                                                    |
//! | ---------------------- | ------------------------------------------------------------ |
//! | [`friction_factor`]    | smoothstep, `RE_LAMINAR`/`RE_TURBULENT`, Darcy friction factor shared by Pipe/Bend/RectChannel |
//! | [`pipe`]               | Darcy–Weisbach with Swamee–Jain friction                     |
//! | [`heated_pipe`]        | Pipe + wall heat transfer (optionally Miropolskii boiling)   |
//! | [`orifice`]            | ISO/AGA expansibility Y orifice (+ helpers)                  |
//! | [`cavitating_venturi`] | real-fluid venturi with smooth choked/non-choked blend       |
//! | [`flow_resistance`]    | constant-K resistance                                        |
//! | [`custom_resistance`]  | constant K or tabulated K(Re)                                |
//! | [`valve`]              | position-scheduled effective-CdA orifice                     |
//! | [`check_valve`]        | orifice forward, smoothly blocked reverse                    |
//! | [`dynamic_check_valve`]| spring-mass-damper poppet ODE (stateful)                     |
//! | [`relief_valve`]       | crack/full-open opening fraction + reverse blocking          |
//! | [`regulator`]          | softmin downstream-pressure residual                         |
//! | [`pump`]               | pressure rise vs volumetric flow curve                       |
//! | [`bend`]               | Idelchik/Crane K-factor + arc friction                       |
//! | [`area_change`]        | sudden expansion/contraction with Bernoulli recovery         |
//! | [`flow_source`]        | imposed mass flow (schedule or controller override)          |
//! | [`dp_table`]           | tabulated ΔP(ṁ)                                              |
//! | [`rect_channel`]       | rectangular microchannel, exact laminar duct resistance      |
//! | [`capillary_channel`]  | partly filled rectangular channel (state owned by `capillary`) |
//! | [`injector`]           | two-phase injector: Dyer NHNE, SPI or HEM mass flow          |
//! | [`nozzle`]             | converging–diverging nozzle: choked flow, thrust, I_sp       |
//! | [`isentrope`]          | real-fluid isentropic expansion shared by injector and nozzle |
//! | [`heat_exchanger`]     | two-stream ε-NTU / zone-analysis exchanger coupled to a second branch |
//! | [`turbomachinery`]     | turbine and compressor: maps, Stodola ellipse, isentropic work, torque |
//! | [`user_defined`]       | sandboxed user-code (Rhai) component                         |
//! | [`registry`]           | one exhaustive `match` on the schema's component enum        |
//! | [`factory`]            | per-branch instantiation incl. user-component compilation    |
//!
//! # One generic pressure drop per component
//!
//! Each component writes its `ΔP` once, generic over
//! [`Scalar`](crate::scalar::Scalar), and the two trait methods instantiate it
//! for `f64` and `Dual`.  The generic code follows the operation order of the
//! scalar path of the TypeScript reference solver, so the `f64` instantiation
//! matches the goldens bit for bit; where the reference dual path associates
//! products differently the Dual values agree to a few ulp (the derivative is
//! exact in both).  Components with no dual path (pump, dpTable, regulator,
//! reliefValve, cavitatingVenturi, flowSource, user components) return
//! `supports_dual() == false` and the solver falls back to its
//! finite-difference Jacobian column.
//!
//! # Purity
//!
//! `pressure_drop*` take `&self` and must be pure functions of their
//! arguments and the component's frozen state: the solver calls them at
//! interior operating points of its own choosing (Newton iterates, FD
//! perturbations, zero-flow linearisation).  Time-integrated state
//! (`DynamicCheckValve`, `CapillaryChannel`) changes only through
//! [`BranchComponent::advance_state`], once per accepted transient step.

// `!(x > 0.0)` is deliberate throughout: unlike `x <= 0.0` it is also true for
// NaN, which is how the guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use crate::dual::Dual;
use crate::fluids::{FluidError, FluidModel};
use crate::schema::Pair;
use crate::usercode::sandbox::UserCodeError;

pub mod area_change;
pub mod bend;
pub mod capillary_channel;
pub mod cavitating_venturi;
pub mod check_valve;
pub mod custom_resistance;
pub mod dp_table;
pub mod dynamic_check_valve;
pub mod factory;
pub mod flow_resistance;
pub mod flow_source;
pub mod friction_factor;
pub mod heat_exchanger;
pub mod heated_pipe;
pub mod injector;
pub mod isentrope;
pub mod nozzle;
pub mod orifice;
pub mod pipe;
pub mod pump;
pub mod rect_channel;
pub mod registry;
pub mod regulator;
pub mod relief_valve;
pub mod turbomachinery;
pub mod user_defined;
pub mod valve;

pub use area_change::AreaChange;
pub use bend::Bend;
pub use capillary_channel::{
    CapillaryChannel, CapillaryChannelOptions, rect_burst_pressure, rect_capillary_pressure,
};
pub use cavitating_venturi::CavitatingVenturi;
pub use check_valve::CheckValve;
pub use custom_resistance::CustomResistance;
pub use dp_table::DpTable;
pub use dynamic_check_valve::DynamicCheckValve;
pub use flow_resistance::FlowResistance;
pub use flow_source::FlowSource;
pub use friction_factor::{RE_LAMINAR, RE_TURBULENT, darcy_friction_factor, smoothstep};
pub use heat_exchanger::{HeatExchanger, HeatExchangerSpec};
pub use heated_pipe::HeatedPipe;
pub use injector::{Injector, InjectorInlet};
pub use nozzle::{IdealChamber, Nozzle, NozzleOperatingPoint};
pub use orifice::{
    Orifice, critical_pressure_ratio, expansibility_y, flow_law_residual_pa, orifice_kappa,
};
pub use pipe::Pipe;
pub use pump::{LOCKED_ROTOR_BLEND, LockedRotor, Pump, PumpSpeed};
pub use rect_channel::{
    RectChannel, rect_hydraulic_diameter, rect_laminar_resistance, rect_poiseuille_number,
    rect_shape_factor,
};
pub use regulator::Regulator;
pub use relief_valve::ReliefValve;
pub use turbomachinery::{Compressor, Turbine};
pub use user_defined::UserDefinedComponent;
pub use valve::Valve;

/// A fluid model shared between nodes, branches and user-code accessors.
pub type SharedFluid = Arc<dyn FluidModel>;

/// A failure while evaluating a component.  Only components that call out to
/// user code or to a fluid model can fail; every built-in closed-form law is
/// infallible.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ComponentError {
    #[error(transparent)]
    UserCode(#[from] UserCodeError),
    #[error(transparent)]
    Fluid(#[from] FluidError),
    /// A dual-number evaluation was requested from a component without one
    /// (`supports_dual() == false`).
    #[error("component `{0}` has no dual-number pressure drop")]
    NoDualPath(&'static str),
}

pub type ComponentResult<T> = Result<T, ComponentError>;

/// The optional/contextual arguments of `pressureDrop` beyond `(ṁ, ρ, μ)`.
#[derive(Clone, Copy, Default)]
pub struct DropContext<'a> {
    /// Solver time \[s\]; `None` for steady solves.
    pub t: Option<f64>,
    /// Upstream temperature \[K\] when known.
    pub temperature: Option<f64>,
    /// The branch's working fluid (shared handle: user components keep it
    /// for the duration of a call).
    pub fluid: Option<&'a SharedFluid>,
    /// Endpoint pressures \[Pa\] (used by pressure-sensing components).
    pub p_from: Option<f64>,
    pub p_to: Option<f64>,
}

impl fmt::Debug for DropContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DropContext")
            .field("t", &self.t)
            .field("temperature", &self.temperature)
            .field("fluid", &self.fluid.map(|_| "<fluid>"))
            .field("p_from", &self.p_from)
            .field("p_to", &self.p_to)
            .finish()
    }
}

impl<'a> DropContext<'a> {
    pub fn at_time(t: f64) -> Self {
        Self {
            t: Some(t),
            ..Self::default()
        }
    }
}

/// End flow areas for the kinetic-energy (stagnation-enthalpy) terms when they
/// differ from the momentum-flux areas `area`/`area_out`.  `AreaChange` sets
/// this: its pressure drop already carries the reversible area-change ΔP, so
/// it exposes no `area_out` (the momentum-flux term must not add a second
/// area-change acceleration), while its endpoint velocities are still
/// `ṁ/(ρ A_in)` and `ṁ/(ρ A_out)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndAreas {
    pub from: f64,
    pub to: f64,
}

/// Opaque value copy of a component's time-integrated state
/// ([`BranchComponent::snapshot_state`]).
pub type ComponentSnapshot = Box<dyn Any + Send + Sync>;

/// Which end of a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchEnd {
    From,
    To,
}

pub trait BranchComponent: Send + Sync + fmt::Debug {
    /// The persisted component `type` string (`"pipe"`, …, `"userComponent"`).
    fn type_name(&self) -> &'static str;

    /// Concrete-type access for the solver sites that special-case a component.
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// The underlying [`Pipe`] for `Pipe` and `HeatedPipe`.
    fn as_pipe(&self) -> Option<&Pipe> {
        None
    }

    /// `ΔP = P_from − P_to` \[Pa\] for mass flow `mdot` \[kg/s\] (signed).
    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        mu: f64,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<f64>;

    /// True when [`pressure_drop_dual`](Self::pressure_drop_dual) is
    /// implemented.  Otherwise the solver differentiates this component's
    /// momentum row by finite differences.
    fn supports_dual(&self) -> bool {
        false
    }

    /// Dual-number pressure drop for exact Jacobian derivatives.  `rho` and
    /// `mu` may carry derivatives when the derivative is taken w.r.t. pressure
    /// (e.g. density in an elevation-change branch); pass
    /// `Dual::from(x)` for a constant.
    fn pressure_drop_dual(
        &self,
        _mdot: Dual,
        _rho: Dual,
        _mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Err(ComponentError::NoDualPath(self.type_name()))
    }

    /// True when the branch passes no flow at time `t` (`None`: steady): a
    /// valve at position 0 or a seated dynamic check valve, either without
    /// `leakage`.  The solver then closes the momentum row with ṁ = 0 instead
    /// of the pressure balance, and `pressure_drop` is unbounded.  Like
    /// `pressure_drop`, a pure function of `t` and the frozen state.
    fn closed(&self, _t: Option<f64>) -> bool {
        false
    }

    /// Flow area \[m²\] (`area`).
    fn area(&self) -> Option<f64> {
        None
    }

    /// Hydraulic diameter 4A/P \[m\] for non-circular sections — the Reynolds
    /// length scale in reported results.  `None` = the circle-equivalent
    /// diameter of `area`.
    fn hydraulic_diameter(&self) -> Option<f64> {
        None
    }

    /// Initial ṁ guess \[kg/s\] used when the branch sets no `initialMdot`.
    /// `None` = the network-wide default (0.1 kg/s), which is many orders of
    /// magnitude too large for a microchannel.
    fn default_initial_mdot(&self) -> Option<f64> {
        None
    }

    /// True when `pressure_drop` is smooth with a finite slope at ṁ = 0 and
    /// may carry a non-zero intercept (laminar duct laws, a capillary
    /// pressure).  The residual wrappers then evaluate it exactly at every flow
    /// instead of substituting the zero-flow secant below
    /// `ZERO_FLOW_THRESHOLD` — a fixed 1e-7 kg/s that sits ABOVE most
    /// microfluidic flows and would erase any intercept.
    fn exact_near_zero_flow(&self) -> bool {
        false
    }

    /// Outlet flow area for tapered components (quasi-1-D area change along
    /// the branch, e.g. `Pipe` with `diameterOut`).  `None` = constant area.
    /// Read by the momentum-flux and kinetic-energy terms so acceleration from
    /// area change is captured endpoint-consistently.
    fn area_out(&self) -> Option<f64> {
        None
    }

    /// See [`EndAreas`].
    fn end_areas(&self) -> Option<EndAreas> {
        None
    }

    /// Elevation change from → to \[m\] (0 for components without one).
    fn elevation_change(&self) -> f64 {
        0.0
    }

    /// True when [`branch_heat`](Self::branch_heat) is implemented.
    fn has_branch_heat(&self) -> bool {
        false
    }

    /// Heat rate \[W\] to the stream (`getBranchHeat`).
    fn branch_heat(
        &self,
        _mdot: f64,
        _t_up: f64,
        _cp: f64,
        _fluid: Option<&SharedFluid>,
        _p: Option<f64>,
        _h: Option<f64>,
    ) -> ComponentResult<f64> {
        Ok(0.0)
    }

    /// True when the component owns time-integrated state (`advanceState`
    /// defined).
    fn is_stateful(&self) -> bool {
        false
    }

    /// Advance branch-owned time-integrated state (e.g. a spring-mass
    /// valve-position ODE — see [`DynamicCheckValve`]) by one ACCEPTED
    /// transient step of size `dt`, using the ṁ / pFrom / pTo of the step just
    /// solved.  Called exactly once per accepted step — NEVER during the
    /// Newton solve, so `pressure_drop*` stay pure for every trial iterate
    /// and FD perturbation.  Steady solves and the very first transient step
    /// never call this: a stateful component's constructor must set a
    /// physically sane initial state.
    fn advance_state(&mut self, _dt: f64, _mdot: f64, _p_from: f64, _p_to: f64) {}

    /// Snapshot / restore of the time-integrated state, so a driver can advance
    /// the component along a CANDIDATE trajectory and roll back when the
    /// candidate is rejected (adaptive step doubling does exactly this).  The
    /// snapshot is opaque to the caller and a value copy.
    fn snapshot_state(&self) -> Option<ComponentSnapshot> {
        None
    }

    fn restore_state(&mut self, _snapshot: &(dyn Any + Send + Sync)) {}

    /// The time-integrated state as O(1) dimensionless numbers (e.g. a valve's
    /// fractional opening), same length and order on every call, for the
    /// adaptive error norm.  A component whose dynamics can drive the step
    /// size — a poppet that slams shut inside a step — must expose them here,
    /// or the error controller cannot see the motion it is failing to
    /// resolve.
    fn dynamic_state(&self) -> Vec<f64> {
        Vec::new()
    }
}

/// Flow area at a branch endpoint for kinetic-energy (v²/2) bookkeeping:
/// `end_areas` when the component declares them, otherwise the momentum-flux
/// areas (`area_out` at the `to` end of a taper).
pub fn kinetic_end_area(comp: &dyn BranchComponent, end: BranchEnd) -> Option<f64> {
    if let Some(e) = comp.end_areas() {
        return Some(match end {
            BranchEnd::From => e.from,
            BranchEnd::To => e.to,
        });
    }
    match end {
        BranchEnd::To => comp.area_out().or_else(|| comp.area()),
        BranchEnd::From => comp.area(),
    }
}

/// Piecewise-linear schedule lookup, clamped to the end values (shared by the
/// Valve/FlowSource schedules).
pub fn interpolate_schedule(schedule: &[Pair], t: f64) -> f64 {
    let Some(first) = schedule.first() else {
        return 0.0;
    };
    let last = schedule[schedule.len() - 1];
    if t <= first[0] {
        return first[1];
    }
    if t >= last[0] {
        return last[1];
    }
    for w in schedule.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t >= a[0] && t <= b[0] {
            let dt = b[0] - a[0];
            if dt == 0.0 {
                return a[1];
            }
            let frac = (t - a[0]) / dt;
            return a[1] + frac * (b[1] - a[1]);
        }
    }
    last[1]
}
