//! The Newton kernel: the nonlinear residual R(x) of one solve attempt and its
//! two Jacobian builders.
//!
//! The unknown vector x is laid out by the [`DofMap`]: internal-node pressures
//! P \[Pa\], branch mass flows ṁ \[kg/s\], then a packed energy block holding
//! each participating node's h \[J/kg\].  Residual rows follow the same layout:
//!
//! * mass rows      — Σṁ into node − storage dρV/dt (transient),
//! * momentum rows  — P_from − P_to − ΔP(ṁ, …) − accel − inertia
//!   (component closures: FlowSource/orifice/venturi/regulator rows are
//!   `ṁ − ṁ_expected` or a pressure-unit closure instead),
//! * energy rows    — enthalpy flux + heat sources − d(m·u)/dt.
//!
//! Jacobian builders:
//! * [`NewtonKernel::numerical_jacobian`] — column-by-column finite
//!   differences with dome-aware step heuristics ([`NewtonKernel::fd_jacobian_column`]);
//! * [`NewtonKernel::hybrid_jacobian`] — exact dual-number derivatives
//!   everywhere the residual is differentiable, with per-entry FD patches for
//!   the genuinely non-differentiable pieces.  For real fluids a per-build
//!   property cache reduces property calls from O(nodes × columns) to
//!   O(nodes).
//!
//! # One residual, two instantiations
//!
//! The rows are written once, generic over the evaluation `Mode`: `f64` is the
//! scalar path and [`Dual`] the dual path.  Where the two paths differ, the
//! difference is selected on `S::HAS_DERIVATIVE`:
//!
//! * **property source** — the scalar path calls `safeStatePH` at the iterate,
//!   the dual path chains a per-build cache of `statePH` + `derivativesPH`
//!   (`Mode::ph`); the scalar storage term uses `safeInternalEnergyPH`, the
//!   dual one the identity u = h − P/ρ (`Mode::u_curr`);
//! * **value-only rows** — orifice (Y-factor), cavitating venturi, regulator,
//!   components without a dual pressure drop, HeatedPipe branch heat and the
//!   junction closure are evaluated as values on the scalar path; on the dual
//!   path they contribute no derivative and their (row, column) entries are
//!   recorded for the FD patch (`Mode::mark_fd`).  The dual path never
//!   needs their value (only `.d` of the dual residual is read), so it is not
//!   computed;
//! * **operation order** — a few products associate differently on the dual
//!   path (`(L/A)·(Δṁ/dt)`, `½·(v·v)`, the elevation `ρ·(g·Δz)`, the absolute
//!   value of ṁ as `sign·ṁ`, the limiter clamp by value comparison), so both
//!   Jacobian paths match the TypeScript reference solver bit for bit.
//!
//! The component special cases of the momentum rows are a static
//! [`MomentumClosure`] classification made once at context build.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::conductor_h::{HMap, compute_conductor_h_map, effective_h};
use super::dof_map::{DofKind, DofMap, EnergyKind};
use super::draw::{ActiveDraws, DrawnState, saturated_draw};
use super::interfaces::{InterfaceHistory, SEALED_MASS_TIME, VolumeLaw, positions_in};
use super::law_memo::{LawMemo, lift};
use super::matrix::Matrix;
use super::mixture::{MixturePh, mixture_in_dome};
use super::pressure_drop::{DropScalar, component_pressure_drop};
use super::props::{clamp_to_valid_ph_for, safe_internal_energy_ph, safe_state_ph};
use super::tanks::{GasZone, TankExchange, ZoneStates, box_ncp_row, ncp_row};
use super::thermal::{ThermalOptions, WallResponse};
use super::turbomachinery::{
    MachineIn, ideal_gas, pump_power_into_fluid, thermally_perfect, work_into_fluid,
};
use super::types::{
    ConductorKind, MomentumClosure, SolverContext, SolverError, SolverResult, StepState,
    area_or_nan,
};
use crate::components::heat_exchanger::StreamInlet;
use crate::components::isentrope::{hem_mass_flux, hem_mass_flux_with_partials};
use crate::components::turbomachinery::{
    MachineInlet, TurbineFlow, real_isentropic_dh, real_isentropic_dh_with_partials,
};
use crate::components::{
    BranchEnd, DropContext, IdealChamber, InjectorInlet, flow_law_residual_pa, kinetic_end_area,
    orifice_kappa,
};
use crate::dual::Dual;
use crate::fluids::{
    FluidModel, FluidModelExt, FluidPhase, MixtureFluidModel, MixturePhPartials, MixtureState,
    PHDerivatives, PHState,
};
use crate::js_compat::{js_max, js_min};
use crate::perf::{
    JacobianKind, enter_jacobian, leave_jacobian, perf_enabled, record_residual_eval,
};
use crate::scalar::Scalar;
use crate::schema::MomentumFluxScheme;

/// The per-evaluation inputs of the kernel, passed in so the step driver can
/// mutate the state and context between outer iterations while the kernel
/// persists.
#[derive(Clone, Copy)]
pub struct KernelIo<'a> {
    pub ctx: &'a SolverContext,
    pub state: &'a StepState,
    pub prev_state: Option<&'a StepState>,
}

/// Whether a solve uses the coupled enthalpy system [P, ṁ, h]
/// (settings.kineticEnergy, or a network with a heat exchanger; see
/// [`SolverContext::coupled_energy`]).  There is no fluid-class gate: every
/// `FluidModel` implements `state_ph`, so any EOS rides the same formulation.
/// Species mixtures keep the segregated path.
///
/// Steady: always true when kineticEnergy is on.  Transient: true for the
/// analytic (non-real-fluid) EOS classes — what lets a reacting junction run
/// in transient; transient REAL FLUID solves keep their `use_extended_system`
/// path instead (mutually exclusive with this flag by construction).
pub fn use_coupled_h_mode(ctx: &SolverContext, dt: Option<f64>) -> bool {
    if !ctx.coupled_energy() || ctx.has_species {
        return false;
    }
    if dt.is_none() {
        return true;
    }
    !ctx.is_real_fluid
}

/// Whether `node` feeds a restriction (orifice, valve) as a two-phase
/// mixture, so the branch takes the homogeneous-equilibrium flow law: a
/// single-fluid statePH node whose published quality lies strictly inside
/// the dome, or a `realMixture` node with a component inside its own dome
/// at the published state ([`mixture_in_dome`]).  The state is the node
/// state's, fixed during an inner Newton solve, so the closure does not
/// switch between iterates.  A mixture of one present component is then
/// that fluid's two-phase state and takes the pure fluid's law.
pub(crate) fn two_phase_restriction_inlet(
    ctx: &SolverContext,
    state: &StepState,
    node: usize,
) -> bool {
    if ctx.node_mixture[node].is_some() {
        return mixture_in_dome(ctx, state, node);
    }
    let caps = ctx.node_fluid[node].capabilities();
    !ctx.has_species
        && caps.two_phase
        && caps.enthalpy_state
        && matches!(state.quality(node), Some(q) if q > 0.0 && q < 1.0)
}

/// statePH-path properties of one node in the evaluation scalar.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PhS<S> {
    pub t: S,
    pub rho: S,
    pub mu: S,
}

/// Per-node, per-Jacobian-build property table entry for the dual path: the
/// `state_ph` value and the analytic partials of `derivatives_ph` at the
/// build's base state, obtained ONCE per node per build.  Every Jacobian
/// column then chains its seed direction through this table — pure arithmetic,
/// zero property calls.
#[derive(Debug, Clone)]
struct DualPropEntry {
    st: PHState,
    der: PHDerivatives,
    /// A mixture node's (∂ρ/∂Y_k, ∂T/∂Y_k)_P,h, one per component.
    mix: Option<MixtureYPartials>,
}

/// The mass-fraction partials of a mixture node's `(P, h, Y)` flash, every
/// Y_k taken as independent ([`MixturePhPartials`]).  Chained along the
/// derivatives of the full composition Y_1 … Y_N, whose last entry is
/// 1 − Σ Y_k of the columns, they give each column the constrained
/// derivative ∂/∂Y_k − ∂/∂Y_N.
#[derive(Debug, Clone)]
struct MixtureYPartials {
    drho_dy: Vec<f64>,
    dt_dy: Vec<f64>,
}

/// The `(P, h, Y)` state of mixture node `node` (mixture `m`), seeded from
/// the node's state in `io.state` ([`super::mixture::mixture_state_ph`]).
fn mixture_ph_state(
    io: &KernelIo<'_>,
    node: usize,
    m: usize,
    p: f64,
    h: f64,
    y: &[f64],
) -> SolverResult<MixturePh> {
    super::mixture::mixture_state_ph(io.ctx, io.state, node, m, p, h, y)
}

/// Memo key of a scalar mixture evaluation: the exact doubles.
fn mixture_key(p: f64, h: f64, y: &[f64]) -> Vec<u64> {
    let mut k = Vec::with_capacity(2 + y.len());
    k.push(p.to_bits());
    k.push(h.to_bits());
    k.extend(y.iter().map(|v| v.to_bits()));
    k
}

/// How the generic residual obtains properties and records FD patches.
pub(crate) trait Mode<S: DropScalar> {
    /// Properties of `node` at `(p, h)` on the statePH path.
    fn ph(&mut self, io: &KernelIo<'_>, node: usize, p: S, h: S) -> SolverResult<PhS<S>>;
    /// Density at `(p, T)` on the frozen-T path (species mixture aware).
    fn rho_pt(&mut self, io: &KernelIo<'_>, node: usize, p: S, t: f64) -> SolverResult<S>;
    /// Viscosity at `(p, T)` on the frozen-T path.
    fn mu_pt(&mut self, io: &KernelIo<'_>, node: usize, p: S, t: f64) -> SolverResult<S>;
    /// Internal energy of the storage term at the iterate.
    fn u_curr(&mut self, io: &KernelIo<'_>, node: usize, p: S, h: S, rho: S) -> SolverResult<S>;
    /// Record that `row` has a non-differentiable piece depending on `cols`.
    fn mark_fd(&mut self, row: usize, cols: &[usize]);
    /// Isobaric specific heat of `node` at `(p, h)` (see [`state_cp`]).
    fn cp(&mut self, io: &KernelIo<'_>, node: usize, p: S, h: S) -> SolverResult<S>;
    /// Set the full compositions Y_1 … Y_N of the mixture nodes at the
    /// iterate, by node index (`None` for a node of a pure fluid).
    fn set_mixture_y(&mut self, ys: Vec<Option<Vec<S>>>);
    /// The composition of mixture node `node` at the iterate.
    fn mixture_y(&self, node: usize) -> Option<&[S]>;
}

/// Isobaric specific heat of a `(P, h)` state: the backend's own value, else
/// `c_p(P, T)` of the fluid's closures (the analytic models publish none on
/// the `(P, h)` path), and `+∞` inside the two-phase dome, the isothermal
/// limit of a capacity rate.
pub(crate) fn state_cp(fluid: &dyn FluidModel, p: f64, st: &PHState) -> SolverResult<f64> {
    Ok(match st.cp {
        Some(cp) => cp,
        None if st.phase == FluidPhase::TwoPhase => f64::INFINITY,
        None => fluid.cp(p, st.t)?,
    })
}

#[derive(Default)]
struct ScalarMode {
    ys: Vec<Option<Vec<f64>>>,
    /// The last mixture state of each node in this evaluation, by its
    /// exact inputs: the rows read a node's state many times.
    memo: Vec<Option<(Vec<u64>, MixturePh)>>,
}

impl ScalarMode {
    /// The `(P, h, Y)` state of mixture node `node` at the iterate's Y.
    fn mixture_state(
        &mut self,
        io: &KernelIo<'_>,
        node: usize,
        m: usize,
        p: f64,
        h: f64,
    ) -> SolverResult<&MixturePh> {
        let y = self
            .ys
            .get(node)
            .and_then(|v| v.as_deref())
            .ok_or(SolverError::Invariant("mixture node without a composition"))?;
        let key = mixture_key(p, h, y);
        if self.memo.len() < io.ctx.nodes.len() {
            self.memo.resize_with(io.ctx.nodes.len(), || None);
        }
        let hit = matches!(&self.memo[node], Some((k, _)) if *k == key);
        if !hit {
            let v = mixture_ph_state(io, node, m, p, h, y)?;
            self.memo[node] = Some((key, v));
        }
        Ok(&self.memo[node].as_ref().expect("filled above").1)
    }
}

impl Mode<f64> for ScalarMode {
    fn ph(&mut self, io: &KernelIo<'_>, node: usize, p: f64, h: f64) -> SolverResult<PhS<f64>> {
        if let Some(m) = io.ctx.node_mixture[node] {
            let v = self.mixture_state(io, node, m, p, h)?;
            return Ok(PhS {
                t: v.st.t,
                rho: v.st.rho,
                mu: v.mu,
            });
        }
        let st = safe_state_ph(&*io.ctx.node_fluid[node], p, h)?;
        Ok(PhS {
            t: st.t,
            rho: st.rho,
            mu: st.mu,
        })
    }

    fn rho_pt(&mut self, io: &KernelIo<'_>, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        let ctx = io.ctx;
        if ctx.has_species
            && let Some(mix) = &ctx.mixture_fluid
        {
            let y = io.state.node_y[node]
                .as_deref()
                .cloned()
                .unwrap_or_default();
            return Ok(mix.density_mix(p, t, &y));
        }
        Ok(ctx.node_fluid[node].density(p, t)?)
    }

    fn mu_pt(&mut self, io: &KernelIo<'_>, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        let ctx = io.ctx;
        if ctx.has_species
            && let Some(mix) = &ctx.mixture_fluid
        {
            let y = io.state.node_y[node]
                .as_deref()
                .cloned()
                .unwrap_or_default();
            return Ok(mix.viscosity_mix(p, t, &y));
        }
        Ok(ctx.node_fluid[node].viscosity(p, t)?)
    }

    fn u_curr(
        &mut self,
        io: &KernelIo<'_>,
        node: usize,
        p: f64,
        h: f64,
        _rho: f64,
    ) -> SolverResult<f64> {
        if let Some(m) = io.ctx.node_mixture[node] {
            return Ok(self.mixture_state(io, node, m, p, h)?.st.u);
        }
        safe_internal_energy_ph(&*io.ctx.node_fluid[node], p, h)
    }

    #[inline]
    fn mark_fd(&mut self, _row: usize, _cols: &[usize]) {}

    fn cp(&mut self, io: &KernelIo<'_>, node: usize, p: f64, h: f64) -> SolverResult<f64> {
        if let Some(m) = io.ctx.node_mixture[node] {
            return mixture_cp(&self.mixture_state(io, node, m, p, h)?.st);
        }
        let f = &*io.ctx.node_fluid[node];
        state_cp(f, p, &safe_state_ph(f, p, h)?)
    }

    fn set_mixture_y(&mut self, ys: Vec<Option<Vec<f64>>>) {
        self.ys = ys;
    }

    fn mixture_y(&self, node: usize) -> Option<&[f64]> {
        self.ys.get(node).and_then(|v| v.as_deref())
    }
}

/// Isobaric specific heat of a mixture state: `+∞` in a two-phase state, as
/// [`state_cp`] gives a pure fluid in its dome; undefined where
/// (∂p/∂ρ)_T = 0 outside one, which no row can use.
fn mixture_cp(st: &MixtureState) -> SolverResult<f64> {
    // A component inside its dome takes the pure fluid's dome value
    // (`state_cp`, `MixtureState::published_cp`).
    if st.has_two_phase_component() {
        return Ok(f64::INFINITY);
    }
    st.cp.ok_or(SolverError::Fluid(crate::fluids::FluidError::Property(
        "realMixture: isobaric specific heat undefined (a single present component inside its dome)"
            .into(),
    )))
}

struct DualMode<'c> {
    cache: &'c [Option<DualPropEntry>],
    fd_rows: &'c mut BTreeMap<usize, BTreeSet<usize>>,
    collect: bool,
    ys: Vec<Option<Vec<Dual>>>,
}

impl Mode<Dual> for DualMode<'_> {
    /// Chain the cached per-build value + analytic partials along the seed:
    /// ρ.d = ∂ρ/∂P|h·P.d + ∂ρ/∂h|P·h.d (and likewise T, cp).  μ follows the
    /// pinned frozen-μ convention of `state_ph_dual` (μ.d = 0).
    fn ph(&mut self, _io: &KernelIo<'_>, node: usize, p: Dual, h: Dual) -> SolverResult<PhS<Dual>> {
        let e = self.cache[node]
            .as_ref()
            .ok_or(SolverError::Invariant("dual property cache miss"))?;
        let pd = p.d;
        let hd = h.d;
        let mut t_d = e.der.dt_dp_h * pd + e.der.dt_dh_p * hd;
        let mut rho_d = e.der.drho_dp_h * pd + e.der.drho_dh_p * hd;
        if let Some(mix) = &e.mix {
            let y = self.ys[node]
                .as_deref()
                .ok_or(SolverError::Invariant("mixture node without a composition"))?;
            for (k, yk) in y.iter().enumerate() {
                t_d += mix.dt_dy[k] * yk.d;
                rho_d += mix.drho_dy[k] * yk.d;
            }
        }
        Ok(PhS {
            t: Dual::new(e.st.t, t_d),
            rho: Dual::new(e.st.rho, rho_d),
            mu: Dual::new(e.st.mu, 0.0),
        })
    }

    fn rho_pt(&mut self, io: &KernelIo<'_>, node: usize, p: Dual, t: f64) -> SolverResult<Dual> {
        Ok(io.ctx.node_fluid[node].state_pt_dual(p, t)?.rho)
    }

    fn mu_pt(&mut self, io: &KernelIo<'_>, node: usize, p: Dual, t: f64) -> SolverResult<Dual> {
        Ok(io.ctx.node_fluid[node].state_pt_dual(p, t)?.mu)
    }

    /// u ≡ h − P/ρ identically; chaining the cached ρ partials gives the exact
    /// ∂u/∂· with zero extra property calls.
    fn u_curr(
        &mut self,
        _io: &KernelIo<'_>,
        _node: usize,
        p: Dual,
        h: Dual,
        rho: Dual,
    ) -> SolverResult<Dual> {
        Ok(h - p / rho)
    }

    fn mark_fd(&mut self, row: usize, cols: &[usize]) {
        if !self.collect {
            return;
        }
        let s = self.fd_rows.entry(row).or_default();
        s.extend(cols.iter().copied());
    }

    /// The cached state's c_p, chained along the seed through the cached c_p
    /// partials as `state_ph_dual` does (frozen when the backend publishes
    /// none, the convention of the incompressible fits).
    fn cp(&mut self, io: &KernelIo<'_>, node: usize, p: Dual, h: Dual) -> SolverResult<Dual> {
        let e = self.cache[node]
            .as_ref()
            .ok_or(SolverError::Invariant("dual property cache miss"))?;
        if e.mix.is_some() {
            // The mixture's c_p carries no derivative (the adapter's
            // convention, `MixtureAtComposition`); a two-phase state's is
            // the dome value, as `mixture_cp`.
            if e.st.cp.is_none() && e.st.phase == FluidPhase::TwoPhase {
                return Ok(Dual::new(f64::INFINITY, 0.0));
            }
            let v = e.st.cp.ok_or(SolverError::Invariant(
                "mixture c_p undefined at a cached state",
            ))?;
            return Ok(Dual::new(v, 0.0));
        }
        let v = state_cp(&*io.ctx.node_fluid[node], p.v, &e.st)?;
        let d = e.der.dcp_dp_h.unwrap_or(0.0) * p.d + e.der.dcp_dh_p.unwrap_or(0.0) * h.d;
        Ok(Dual::new(v, if v.is_finite() { d } else { 0.0 }))
    }

    fn set_mixture_y(&mut self, ys: Vec<Option<Vec<Dual>>>) {
        self.ys = ys;
    }

    fn mixture_y(&self, node: usize) -> Option<&[Dual]> {
        self.ys.get(node).and_then(|v| v.as_deref())
    }
}

/// Scratch buffers of the upwind momentum-flux face pass.
#[derive(Default)]
struct FaceScratch<S> {
    u_face: Vec<S>,
    rho_don: Vec<S>,
    feeders: Vec<Vec<usize>>,
    cols: Vec<usize>,
}

/// The fluid state at the pressure-upstream end of a branch, as its momentum
/// row needs it.
struct UpstreamState<S> {
    up_node: usize,
    up_p: S,
    /// Density used by the row's pressure drop (after any endpoint averaging).
    rho: S,
    /// Density of the upstream node's own state, as a plain number.
    rho_upstream: f64,
    mu: S,
    /// Upstream temperature \[K\].
    up_t: f64,
}

/// Enthalpy flows of one node for its energy row.
struct EnergyFlows<S> {
    /// Σ ṁ_in·(h_up + v²/2) (+ branch heat, added later) \[W\].
    h_sum: S,
    /// Σ ṁ_out \[kg/s\].
    sum_out: S,
    /// Σ ṁ_out·v²/2 carried out \[W\].
    ke_out: S,
    /// The node has an outflow or a conductor (else its energy row is
    /// degenerate).
    has_energy_coupling: bool,
}

/// The terms of one node's energy balance.
struct EnergyBalance<S> {
    p_curr: S,
    h_curr: S,
    rho_curr: S,
    h_sum: S,
    sum_out: S,
    ke_out: S,
    /// Heat input \[W\].
    q: f64,
    /// Convection heat rate \[W\].
    q_conv: S,
    has_energy_coupling: bool,
}

/// The residual evaluator and the Jacobian builders for one Newton attempt.
pub struct NewtonKernel {
    pub dt: Option<f64>,
    pub t: Option<f64>,
    pub use_extended_system: bool,
    /// Coupled enthalpy system [P, ṁ, h] (settings.kineticEnergy): every
    /// internal node carries an h unknown regardless of EOS class, properties
    /// come from statePH, and the energy rows transport stagnation enthalpy
    /// h₀ = h + v²/2, solved SIMULTANEOUSLY with mass/momentum (the segregated
    /// energy Picard is unstable near choking).  Mutually exclusive with
    /// `use_extended_system`.
    pub use_coupled_h: bool,
    /// Column layout of the unknown vector.
    pub dof: DofMap,
    /// Rebound per outer Picard iteration (h-map under-relaxation).
    pub conductor_h_map: HMap,
    /// The walls as the fluid energy rows see them, rebuilt with the h map
    /// after every wall solve (see [`WallResponse`]).
    pub wall_response: Option<WallResponse>,
    /// Enthalpy is the primary energy state (h columns exist).
    h_primary: bool,
    /// Node properties come from statePH(P, h) rather than (P, T), decided
    /// PER NODE: real-fluid nodes always, and every node when the vector
    /// carries h columns.  Tabulated at build (a node's EOS class cannot
    /// change during a solve).
    use_ph: Vec<bool>,
    /// Whether ANY node reads properties through statePH.
    any_ph: bool,
    /// The segregated ideal-gas stagnation-temperature closure (provably dead
    /// since `use_coupled_h_mode` covers transient analytic kineticEnergy
    /// solves; kept as the documented fallback).
    compressible_ke: bool,
    /// Thermochemistry junction (energy-row closure) at each node.
    junction_of_node: Vec<Option<usize>>,
    /// Fuel mass flow a burner junction adds at each node \[kg/s\].
    fuel_into_node: Vec<f64>,
    junction_inlet: Vec<bool>,
    upwind_flux: bool,
    /// Branches the upwind scheme applies to: areal, non-junction-inlet
    /// branches of a COMPRESSIBLE fluid — ideal gases (R and γ defined)
    /// always, enthalpy-state fluids when settings.kineticEnergy is on.
    upwind_eligible: Vec<bool>,
    /// Per node: the eligible branches that can advect momentum through it.
    areal_incident: Vec<Vec<usize>>,
    /// Per internal node: the (branch, negative) pairs its Σṁ row sums.  A
    /// branch whose two endpoints are the SAME node contributes both its −1
    /// and its +1 entry, in that order.
    mass_incident: Vec<Vec<(usize, bool)>>,
    /// Per internal node: attached branches carrying a branch-heat closure.
    branch_heat_incident: Vec<Vec<usize>>,
    /// Per internal node: `(exchanger, this_stream)` for every heat-exchanger
    /// stream branch with an endpoint at the node.
    hx_incident: Vec<Vec<(usize, bool)>>,
    /// Per-internal-node energy-row scale of the coupled steady h-system \[W\].
    h_power_ref: Vec<f64>,
    stag_t_cache: Vec<Option<f64>>,
    u_prev: Option<Vec<f64>>,
    dual_unsupported: Option<bool>,
    scratch_f64: FaceScratch<f64>,
    scratch_dual: FaceScratch<Dual>,
    /// Smallest finite-difference step of a mass-flow column \[kg/s\]
    /// (see [`NewtonKernel::set_mdot_fd_floor`]).
    mdot_fd_floor: f64,
    x_pert: Vec<f64>,
    x_minus: Vec<f64>,
    r1: Vec<f64>,
    r_minus: Vec<f64>,
    r_dual: Vec<Dual>,
    x_dual: Vec<Dual>,
    /// Real-fluid nozzle, injector and turbine-nozzle mass flows by branch.
    flow_memo: RefCell<LawMemo>,
    /// Real-fluid isentropic enthalpy changes of the turbomachines by branch.
    work_memo: RefCell<LawMemo>,
    /// The phase each branch end draws in this step (`solver::draw`).
    draws: ActiveDraws,
    /// Per node index: the tank whose zone the node is and the sign of the
    /// tank's exchange in the node's balances (+1 ullage, −1 liquid).
    tank_zone: Vec<Option<(usize, f64)>>,
}

/// The mass balance of one internal node over a transient step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeMassBalance {
    /// |Σṁ_in − Σṁ_out − Δ(ρV)/dt| \[kg/s\]: the mass row.
    pub imbalance: f64,
    /// Σ|ṁ| of the branches at the node \[kg/s\].
    pub throughput: f64,
    /// The node's mass at the start of the step over dt, ρ_prev·V/dt \[kg/s\].
    pub content_rate: f64,
}

/// Absolute floor \[kg/s\] of the finite-difference step of a mass-flow
/// column: the step is max(|ṁ|·1e-6, floor), so 1e-6 is the step's
/// characteristic flow magnitude (1 kg/s) times the relative step.  At rest
/// it is the zero-flow secant that gives a row quadratic in ṁ a nonzero
/// slope.
pub const MDOT_FD_FLOOR: f64 = 1e-6;

/// Finite-difference step of a mass-fraction column: the relative step 1e-6
/// of the legacy columns on the column's scale of 1 (a mass fraction's
/// range).
const MASS_FRACTION_FD_STEP: f64 = 1e-6;

/// Smallest finite-difference step of a mixture node's P, h or
/// mass-fraction column that keeps clear of a component's saturation
/// boundary, relative to the column's scale max(|x_k|, 1).  The mixture
/// flash converges to 1e-13 relative (`real_mixture::FLASH_TOLERANCE`), so
/// at this step its noise is about 1e-4 of the difference; one-sided
/// differences at 5e-9 relative in h and 1e-9 in Y agree with the analytic
/// entries to 1e-6 at the N₂O edges of `tests/real_mixture_network.rs`.
const MIXTURE_FD_STEP_FLOOR: f64 = 1e-9;

#[inline]
fn sign_abs<S: Scalar>(m: S) -> S {
    // `Math.abs` on the scalar path; `mul(constant(sign), m)` on the dual path
    // (the two differ only in the subgradient at exactly 0).
    if S::HAS_DERIVATIVE {
        m * if m.value() >= 0.0 { 1.0 } else { -1.0 }
    } else {
        m.abs()
    }
}

impl NewtonKernel {
    /// `makeKernel`.
    pub fn new(
        io: &KernelIo<'_>,
        dt: Option<f64>,
        t: Option<f64>,
        use_extended_system: bool,
        use_coupled_h: bool,
        dof: DofMap,
        conductor_h_map: HMap,
    ) -> SolverResult<Self> {
        let ctx = io.ctx;
        let state = io.state;
        let n_nodes = ctx.nodes.len();
        let h_primary = use_extended_system || use_coupled_h;
        let use_ph: Vec<bool> = (0..n_nodes)
            .map(|i| h_primary || ctx.node_fluid[i].capabilities().enthalpy_state)
            .collect();
        let any_ph = ctx.is_real_fluid || use_coupled_h;
        let compressible_ke =
            ctx.kinetic_energy && !ctx.is_real_fluid && !ctx.has_species && !use_coupled_h;

        let mut junction_of_node = vec![None; n_nodes];
        let mut junction_inlet = vec![false; ctx.n_branch];
        let mut fuel_into_node = vec![0.0; n_nodes];
        for (k, jn) in ctx.junctions.iter().enumerate() {
            match jn.fuel_source() {
                Some(fuel) => fuel_into_node[jn.node_idx] = fuel.fuel_flow,
                None => junction_of_node[jn.node_idx] = Some(k),
            }
            for &idx in &jn.inlet_branch_idx {
                junction_inlet[idx] = true;
            }
        }

        let upwind_flux = ctx.momentum_flux_scheme == MomentumFluxScheme::Upwind;
        let upwind_eligible: Vec<bool> = ctx
            .branches
            .iter()
            .enumerate()
            .map(|(k, b)| {
                if b.component.area().is_none() || junction_inlet[k] {
                    return false;
                }
                let f = &ctx.branch_fluid[k];
                if f.gas_constant().is_some() && f.gamma().is_some() {
                    return true;
                }
                ctx.kinetic_energy && f.capabilities().enthalpy_state
            })
            .collect();
        let mut areal_incident = vec![Vec::new(); n_nodes];
        for (k, b) in ctx.branches.iter().enumerate() {
            if !upwind_eligible[k] {
                continue;
            }
            areal_incident[b.from_idx].push(k);
            areal_incident[b.to_idx].push(k);
        }

        let mut mass_incident = Vec::with_capacity(ctx.n_int);
        let mut branch_heat_incident = Vec::with_capacity(ctx.n_int);
        for &node in &ctx.internal_nodes {
            let mut v = Vec::new();
            let mut heat = Vec::new();
            for &j in &ctx.incident_branches[node] {
                let b = &ctx.branches[j];
                if b.from_idx == node {
                    v.push((j, true));
                }
                if b.to_idx == node {
                    v.push((j, false));
                }
                if b.component.has_branch_heat() {
                    heat.push(j);
                }
            }
            mass_incident.push(v);
            branch_heat_incident.push(heat);
        }
        let mut hx_incident = vec![Vec::new(); ctx.n_int];
        for (k, hx) in ctx.heat_exchangers.iter().enumerate() {
            for (j, this) in [(hx.branch, true), (hx.other, false)] {
                let b = &ctx.branches[j];
                for end in [b.from_idx, b.to_idx] {
                    if let Some(i) = ctx.nodes[end].internal {
                        hx_incident[i].push((k, this));
                    }
                }
            }
        }

        let mut h_power_ref = Vec::new();
        if use_coupled_h {
            for &node in &ctx.internal_nodes {
                let mut m_ref = 0.1;
                for &j in &ctx.incident_branches[node] {
                    m_ref = js_max(m_ref, state.mdots[j].abs());
                }
                let h_ref = match state.h(node) {
                    Some(h) => h,
                    None => {
                        ctx.node_fluid[node].enthalpy_pt(state.node_p[node], state.node_t[node])?
                    }
                };
                let q_ref = match ctx.fuel_source_of_node(node) {
                    Some(fuel) => ctx.heat_input_of_node(node).abs() + fuel.enthalpy_rate().abs(),
                    None => ctx.heat_input_of_node(node).abs(),
                };
                h_power_ref.push(js_max(js_max(1.0, q_ref), m_ref * js_max(h_ref.abs(), 1e4)));
            }
        }

        let mut tank_zone = vec![None; n_nodes];
        for (k, tank) in ctx.tanks.iter().enumerate() {
            tank_zone[tank.liquid] = Some((k, -1.0));
            tank_zone[tank.ullage] = Some((k, 1.0));
        }

        let wall_response = WallResponse::build(
            ctx,
            state,
            ThermalOptions {
                dt,
                prev_state: io.prev_state,
                t,
            },
            Some(&conductor_h_map),
        )?;

        Ok(NewtonKernel {
            dt,
            t,
            use_extended_system,
            use_coupled_h,
            dof,
            conductor_h_map,
            wall_response,
            h_primary,
            use_ph,
            any_ph,
            compressible_ke,
            junction_of_node,
            fuel_into_node,
            junction_inlet,
            upwind_flux,
            upwind_eligible,
            areal_incident,
            mass_incident,
            branch_heat_incident,
            hx_incident,
            h_power_ref,
            stag_t_cache: vec![None; n_nodes],
            u_prev: None,
            dual_unsupported: None,
            scratch_f64: FaceScratch::default(),
            scratch_dual: FaceScratch::default(),
            mdot_fd_floor: MDOT_FD_FLOOR,
            x_pert: Vec::new(),
            x_minus: Vec::new(),
            r1: Vec::new(),
            r_minus: Vec::new(),
            r_dual: Vec::new(),
            x_dual: Vec::new(),
            flow_memo: RefCell::new(LawMemo::new(ctx.n_branch)),
            work_memo: RefCell::new(LawMemo::new(ctx.n_branch)),
            draws: ActiveDraws::for_step(ctx, io.prev_state, dt),
            tank_zone,
        })
    }

    pub fn n_var(&self) -> usize {
        self.dof.n_var
    }

    /// Drop the memoized per-node stagnation temperatures of the compressible
    /// closure.  Must be called whenever the frozen state maps change.
    ///
    /// Also drops the memoized u_prev: it must come from the LIVE node fluid,
    /// and a reacting junction's outer update swaps the product gas (new cp),
    /// so a u_prev cached across outers would keep the old gas's internal
    /// energy in the storage term.  The isentrope-law memos go with it for
    /// the same reason.
    pub fn invalidate_stag_t_cache(&mut self) {
        self.stag_t_cache.fill(None);
        self.u_prev = None;
        self.flow_memo.get_mut().clear();
        self.work_memo.get_mut().clear();
    }

    /// Whether node `i` reads its properties through statePH.
    pub fn use_ph_for(&self, node: usize) -> bool {
        self.use_ph[node]
    }

    // ── small helpers ─────────────────────────────────────────────────────

    #[inline]
    fn pressure_at<S: Scalar>(&self, io: &KernelIo<'_>, node: usize, x: &[S]) -> S {
        match io.ctx.nodes[node].internal {
            Some(col) => x[col],
            None => S::constant(io.state.node_p[node]),
        }
    }

    #[inline]
    fn energy_col_h(&self, node: usize) -> Option<usize> {
        if self.dof.energy_kind(node) == EnergyKind::H {
            self.dof.energy_col(node)
        } else {
            None
        }
    }

    /// The stream branch `j` draws from `node` when the flow leaves `node`
    /// through a drawing end, from → to (`forward`) or to → from: the
    /// saturated phase, or the share of it the node's step-start inventory
    /// covers (`solver::draw`), and from a tank's liquid zone the share of
    /// ullage gas it ingests (`solver::tanks`); `None` when the end carries
    /// the node state.
    fn drawn_state<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        node: usize,
        forward: bool,
        x: &[S],
    ) -> SolverResult<Option<DrawnState<S>>> {
        let drawn = self.phase_drawn_state(io, mode, j, node, forward, x)?;
        self.with_ingestion(io, mode, j, node, forward, x, drawn)
    }

    /// `drawn`, the stream branch `j` takes out of `node`, with the gas the
    /// outlet ingests when `node` is the liquid zone of a tank with an
    /// outflow: the fraction φ = ṁ_g/ṁ_out (at most 1) of the stream is the
    /// ullage state, the rest `drawn` (or the node state), with ṁ_out the
    /// zone's total outflow.
    #[allow(clippy::too_many_arguments)]
    fn with_ingestion<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        node: usize,
        forward: bool,
        x: &[S],
        drawn: Option<DrawnState<S>>,
    ) -> SolverResult<Option<DrawnState<S>>> {
        let ctx = io.ctx;
        let Some((k, sign)) = self.tank_zone[node] else {
            return Ok(drawn);
        };
        let b = &ctx.branches[j];
        if sign > 0.0 || (if forward { b.from_idx } else { b.to_idx }) != node {
            return Ok(drawn);
        }
        // The blend is formed at ṁ_g = 0 too, where it is the outlet's own
        // stream: its derivative in ṁ_g is what lets Newton open the
        // ingestion flow.  Without it the ingestion and separation columns
        // are equal and opposite in every row once the gap row is active,
        // and the Jacobian is singular.
        let gas = x[self.dof.tank_flow_cols(k)[2]];
        let outflow = Self::outflow(io, node, x);
        if !(gas.value() >= 0.0 && outflow.value() > 0.0) {
            return Ok(drawn);
        }
        let phi = if outflow.value() > gas.value() {
            gas / outflow
        } else {
            S::constant(1.0)
        };
        let own = match drawn {
            Some(d) => d,
            None => {
                let p = self.pressure_at(io, node, x);
                let h = self.node_h_from_x(io, node, x)?;
                let st = mode.ph(io, node, p, h)?;
                DrawnState {
                    h,
                    rho: st.rho,
                    t: st.t,
                    mu: st.mu,
                    fraction: 0.0,
                    phase_quality: 0.0,
                }
            }
        };
        let u = ctx.tanks[k].ullage;
        let p_u = self.pressure_at(io, u, x);
        let h_u = self.node_h_from_x(io, u, x)?;
        let st = mode.ph(io, u, p_u, h_u)?;
        let ullage = DrawnState {
            h: h_u,
            rho: st.rho,
            t: st.t,
            mu: st.mu,
            fraction: 1.0,
            phase_quality: 1.0,
        };
        let mut stream = ullage.limited(phi, own);
        stream.fraction = 0.0;
        Ok(Some(stream))
    }

    /// The total flow out of `node` through its branches at the iterate
    /// \[kg/s\].
    fn outflow<S: Scalar>(io: &KernelIo<'_>, node: usize, x: &[S]) -> S {
        let ctx = io.ctx;
        let mut out = S::constant(0.0);
        for &i in &ctx.incident_branches[node] {
            let (b, m) = (&ctx.branches[i], x[ctx.n_int + i]);
            if b.from_idx == node && m.value() > 0.0 {
                out += m;
            } else if b.to_idx == node && m.value() < 0.0 {
                out -= m;
            }
        }
        out
    }

    /// The phase-selective part of [`drawn_state`](Self::drawn_state).
    fn phase_drawn_state<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        node: usize,
        forward: bool,
        x: &[S],
    ) -> SolverResult<Option<DrawnState<S>>> {
        let ctx = io.ctx;
        let b = &ctx.branches[j];
        if (if forward { b.from_idx } else { b.to_idx }) != node {
            return Ok(None);
        }
        let Some(phase) = self.draws.leaving(j, forward) else {
            return Ok(None);
        };
        let p = self.pressure_at(io, node, x);
        let h = self.node_h_from_x(io, node, x)?;
        let Some(sat) = saturated_draw(&*ctx.node_fluid[node], phase, p, h)? else {
            return Ok(None);
        };
        let Some(f) = self.draws.shortfall(ctx, node, phase, |k| x[ctx.n_int + k]) else {
            return Ok(Some(sat));
        };
        let own = mode.ph(io, node, p, h)?;
        Ok(Some(sat.limited(
            f,
            DrawnState {
                h,
                rho: own.rho,
                t: own.t,
                mu: own.mu,
                fraction: 0.0,
                phase_quality: sat.phase_quality,
            },
        )))
    }

    /// [`drawn_state`](Self::drawn_state) in the direction of branch `j`'s
    /// flow at the iterate (from → to at ṁ = 0).
    fn drawn_outflow<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        node: usize,
        x: &[S],
    ) -> SolverResult<Option<DrawnState<S>>> {
        self.drawn_state(io, mode, j, node, x[io.ctx.n_int + j].value() >= 0.0, x)
    }

    /// The node's h at the iterate: its own column, else the frozen state
    /// (the enthalpyPT fallback covers analytic nodes with no h entry).
    fn node_h_from_x<S: Scalar>(&self, io: &KernelIo<'_>, node: usize, x: &[S]) -> SolverResult<S> {
        if let Some(col) = self.energy_col_h(node) {
            return Ok(x[col]);
        }
        Ok(S::constant(self.frozen_h(io, node)?))
    }

    fn frozen_h(&self, io: &KernelIo<'_>, node: usize) -> SolverResult<f64> {
        if let Some(h) = io.state.h(node) {
            return Ok(h);
        }
        Ok(io.ctx.node_fluid[node].enthalpy_pt(io.state.node_p[node], io.state.node_t[node])?)
    }

    fn static_t_from_stag<S: Scalar>(t0: f64, p: S, mdot: S, a: f64, r: f64, gamma: f64) -> S {
        // T_s = 2·T0 / (1 + √(1 + 4·a·T0)), a = (ṁR/(P·A))²/(2cp)
        let cp = (gamma * r) / (gamma - 1.0);
        let q = (mdot * r) / (p * a);
        let aa = (q * q) / (2.0 * cp);
        (((aa * 4.0) * t0 + 1.0).sqrt() + 1.0).rdiv(2.0 * t0)
    }

    /// Frozen nodal stagnation temperature for the compressible closure:
    /// T0 = T + v²/(2cp) from the CURRENT outer state, with v at this node's
    /// endpoint of its through-flow branch (outflow side preferred).  Memoized
    /// per outer iteration.
    fn node_stag_t(&mut self, io: &KernelIo<'_>, node: usize) -> f64 {
        if let Some(v) = self.stag_t_cache[node] {
            return v;
        }
        let v = Self::compute_node_stag_t(io, node);
        self.stag_t_cache[node] = Some(v);
        v
    }

    fn compute_node_stag_t(io: &KernelIo<'_>, node: usize) -> f64 {
        let ctx = io.ctx;
        let state = io.state;
        let t = state.node_t[node];
        let bf = &ctx.node_fluid[node];
        let (Some(r), Some(gamma)) = (bf.gas_constant(), bf.gamma()) else {
            return t;
        };
        let rho = state.node_rho[node];
        if !(rho > 0.0) {
            return t;
        }
        let cp = (gamma * r) / (gamma - 1.0);
        let endpoint_area = |j: usize, outflow: bool| -> Option<f64> {
            let b = &ctx.branches[j];
            let comp = &b.component;
            let area = comp.area()?;
            if !(area > 0.0) {
                return None;
            }
            let md = state.mdots[j];
            if outflow {
                if b.from_idx == node && md > 0.0 {
                    return Some(area);
                }
                if b.to_idx == node && md < 0.0 {
                    return Some(comp.area_out().unwrap_or(area));
                }
            } else {
                if b.to_idx == node && md > 0.0 {
                    return Some(comp.area_out().unwrap_or(area));
                }
                if b.from_idx == node && md < 0.0 {
                    return Some(area);
                }
            }
            None
        };
        for outflow in [true, false] {
            for j in 0..ctx.n_branch {
                if let Some(a) = endpoint_area(j, outflow) {
                    let v = state.mdots[j] / (rho * a);
                    return t + (v * v) / (2.0 * cp);
                }
            }
        }
        t
    }

    /// Density of `node` at pressure `p` for the momentum-flux terms.
    fn rho_at_node<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        node: usize,
        p: S,
        a_end: f64,
        mdot_ke: S,
        x: &[S],
    ) -> SolverResult<S> {
        if self.use_ph[node] {
            let h = self.node_h_from_x(io, node, x)?;
            return Ok(mode.ph(io, node, p, h)?.rho);
        }
        let t = io.state.node_t[node];
        let nf = &io.ctx.node_fluid[node];
        if self.compressible_ke
            && !io.ctx.has_species
            && let (Some(r), Some(gamma)) = (nf.gas_constant(), nf.gamma())
        {
            let ts =
                Self::static_t_from_stag(self.node_stag_t(io, node), p, mdot_ke, a_end, r, gamma);
            return Ok(p / (ts * r));
        }
        mode.rho_pt(io, node, p, t)
    }

    fn u_prev(&mut self, io: &KernelIo<'_>, internal: usize) -> SolverResult<f64> {
        if self.u_prev.is_none() {
            let ctx = io.ctx;
            let prev = io.prev_state.ok_or(SolverError::MissingPrevState)?;
            let mut v = Vec::with_capacity(ctx.n_int);
            for &node in &ctx.internal_nodes {
                let h_prev = prev.h(node).ok_or(SolverError::PrevStateWithoutEnthalpy)?;
                if let Some(m) = ctx.node_mixture[node] {
                    // At the previous step's own composition, seeded from it.
                    let y_prev = ctx.mixture_y(prev, node).ok_or(SolverError::Invariant(
                        "previous state without a composition",
                    ))?;
                    let prev_io = KernelIo {
                        ctx,
                        state: prev,
                        prev_state: None,
                    };
                    let st =
                        mixture_ph_state(&prev_io, node, m, prev.node_p[node], h_prev, &y_prev)?;
                    v.push(st.st.u);
                    continue;
                }
                v.push(safe_internal_energy_ph(
                    &*ctx.node_fluid[node],
                    prev.node_p[node],
                    h_prev,
                )?);
            }
            self.u_prev = Some(v);
        }
        Ok(self
            .u_prev
            .as_ref()
            .expect("u_prev was filled above when it was empty")[internal])
    }

    // ── the residual ─────────────────────────────────────────────────────

    /// `computeResidual`: the scalar residual at `x` into `r` (resized).
    pub fn compute_residual(
        &mut self,
        io: &KernelIo<'_>,
        x: &[f64],
        r: &mut Vec<f64>,
    ) -> SolverResult<()> {
        if perf_enabled() {
            record_residual_eval();
        }
        r.clear();
        r.resize(self.dof.n_var, 0.0);
        let mut scratch = std::mem::take(&mut self.scratch_f64);
        let res = self.residual_generic(io, x, &mut ScalarMode::default(), r, &mut scratch);
        self.scratch_f64 = scratch;
        res
    }

    /// Convenience: [`compute_residual`](Self::compute_residual) into a new
    /// vector.
    pub fn residual(&mut self, io: &KernelIo<'_>, x: &[f64]) -> SolverResult<Vec<f64>> {
        let mut r = Vec::new();
        self.compute_residual(io, x, &mut r)?;
        Ok(r)
    }

    /// The residual R(x) over x = [P, ṁ (, h)]: mass rows, momentum rows and
    /// (h-primary systems) energy rows, each in its own method.  Generic over
    /// the scalar (`f64` value or `Dual` with derivatives) so the analytic
    /// Jacobian and the residual are one piece of code.
    fn residual_generic<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        x: &[S],
        mode: &mut M,
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        for v in r.iter_mut() {
            *v = S::constant(0.0);
        }
        if !io.ctx.mixtures.is_empty() {
            mode.set_mixture_y(self.mixture_compositions(io, x));
        }
        let tanks = if io.ctx.tanks.is_empty() {
            Vec::new()
        } else {
            self.tank_exchanges(io, mode, x)?
        };
        self.mass_rows(io, x, mode, r, &tanks)?;
        if !self.dof.mixture_nodes.is_empty() {
            self.species_rows(io, x, mode, r, &tanks)?;
        }
        self.upwind_face_pass(io, x, mode, sc)?;
        self.momentum_rows(io, x, mode, r, sc)?;
        self.energy_rows(io, x, mode, r, sc, &tanks)?;
        if !io.ctx.interfaces.is_empty() {
            self.interface_rows(io, x, r);
        }
        if !tanks.is_empty() {
            self.tank_rows(io, x, r, &tanks);
        }
        Ok(())
    }

    /// Whether this evaluation includes the storage / inertia terms of a
    /// transient step.
    fn is_transient(&self, io: &KernelIo<'_>) -> bool {
        self.dt.is_some() && io.prev_state.is_some()
    }

    /// Mass rows (one per internal node, opposite the P columns): the net
    /// inflow Σṁ_in − Σṁ_out, minus the storage rate d(ρV)/dt in a transient.
    /// A gas-cushion node holds liquid in the volume the polytropic gas does
    /// not occupy; an h-primary node reads ρ(P, h); others ρ(P, T) at the
    /// frozen T.
    fn mass_rows<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        x: &[S],
        mode: &mut M,
        r: &mut [S],
        tanks: &[TankExchange<S>],
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let state = io.state;
        let n_int = ctx.n_int;
        let dt = self.dt;
        let transient = self.is_transient(io);
        // ---- Mass rows ----
        for i in 0..n_int {
            let node = ctx.internal_nodes[i];
            let mut sum = S::constant(0.0);
            for &(j, neg) in &self.mass_incident[i] {
                let m = x[n_int + j];
                sum = if neg { sum - m } else { sum + m };
            }
            if self.fuel_into_node[node] != 0.0 {
                sum += S::constant(self.fuel_into_node[node]);
            }
            if let Some((k, sign)) = self.tank_zone[node] {
                let (mass, _) = Self::zone_terms(&tanks[k], sign);
                sum += mass;
            }
            if let Some(law) = &ctx.volume_laws[node] {
                r[i] = self.variable_volume_mass_row(io, mode, node, law, sum, x)?;
            } else if let (true, Some(dt), Some(prev)) = (transient, dt, io.prev_state) {
                let n = &ctx.nodes[node];
                let v = n.volume;
                let p_curr = x[i];
                if let Some((vg0, poly)) = n.gas_cushion {
                    let p_prev = prev.node_p[node];
                    let t_curr = state.node_t[node];
                    let rho_curr = mode.rho_pt(io, node, p_curr, t_curr)?;
                    let p0 = n.pressure.unwrap_or(p_curr.value());
                    let c = p0 * crate::js_compat::js_pow(vg0, poly);
                    let vg_curr = (S::constant(c) / p_curr).powc(1.0 / poly);
                    let vg_prev = crate::js_compat::js_pow(c / p_prev, 1.0 / poly);
                    let vw_curr = vg_curr.rsub(v);
                    let vw_prev = v - vg_prev;
                    r[i] = sum - (rho_curr * (vw_curr - vw_prev)) / dt;
                } else if self.use_ph[node] {
                    let h_curr = self.node_h_from_x(io, node, x)?;
                    let rho_curr = mode.ph(io, node, p_curr, h_curr)?.rho;
                    let rho_prev = prev.node_rho[node];
                    r[i] = sum - ((rho_curr - rho_prev) * v) / dt;
                } else {
                    let t_curr = state.node_t[node];
                    let rho_curr = mode.rho_pt(io, node, p_curr, t_curr)?;
                    let rho_prev = prev.node_rho[node];
                    r[i] = sum - ((rho_curr - rho_prev) * v) / dt;
                }
            } else {
                r[i] = sum;
            }
        }
        Ok(())
    }

    /// The full composition Y_1 … Y_N of every mixture node at the iterate:
    /// the mass-fraction columns of an internal node with the last present
    /// component implied and the absent ones 0
    /// ([`SolverMixture::compose`](super::types::SolverMixture::compose)),
    /// the state's record for a boundary.
    fn mixture_compositions<S: Scalar>(&self, io: &KernelIo<'_>, x: &[S]) -> Vec<Option<Vec<S>>> {
        let ctx = io.ctx;
        (0..ctx.nodes.len())
            .map(|node| {
                let mix = ctx.mixture_of(node)?;
                if let Some((c0, n)) = self.dof.y_cols(node) {
                    Some(mix.compose(&x[c0..c0 + n]))
                } else {
                    ctx.mixture_y(io.state, node)
                        .map(|v| v.into_iter().map(S::constant).collect())
                }
            })
            .collect()
    }

    /// Mass fraction `k` of the flow that leaves node `up` toward a node of
    /// mixture `m`: the node's own Y_k for a node of the mixture, the unit
    /// vector of its component for a node of a pure component fluid.
    fn upwind_fraction<'y, S: Scalar + 'y>(
        ctx: &SolverContext,
        y_of: impl Fn(usize) -> Option<&'y [S]>,
        m: usize,
        up: usize,
        k: usize,
    ) -> SolverResult<S> {
        if ctx.node_mixture[up] == Some(m) {
            return y_of(up)
                .map(|y| y[k])
                .ok_or(SolverError::Invariant("mixture node without a composition"));
        }
        let c = ctx.component_in(m, up).ok_or(SolverError::Invariant(
            "branch joins a mixture node to a fluid that is not one of its components",
        ))?;
        Ok(S::constant(if c == k { 1.0 } else { 0.0 }))
    }

    /// Species mass rows (the free fractions of each internal mixture node,
    /// opposite its mass-fraction columns: every present component but the
    /// last, `SolverMixture::present`), in the sign convention of the mass
    /// rows \[kg/s\]:
    ///
    /// ```text
    ///   Σ_branches q·Y_k,up − (ρ Y_k V − ρⁿ Y_kⁿ Vⁿ)/Δt
    /// ```
    ///
    /// with q the branch flow into the node (−ṁ at its from end, +ṁ at its
    /// to end) and Y_up the composition of the branch's upstream node (the
    /// from node at ṁ ≥ 0, as in `upstream_state`).  ρ and V are the mass
    /// row's, so the present species' rows with the last one implied sum to
    /// the mass row exactly; an absent species has Y = 0 in every term.  A steady node reads the mass row's steady form; a steady
    /// node with no outflow has no composition equation (every term is
    /// inflow) and holds the composition of its state instead.
    fn species_rows<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        x: &[S],
        mode: &mut M,
        r: &mut [S],
        tanks: &[TankExchange<S>],
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let n_int = ctx.n_int;
        let transient = self.is_transient(io);
        for i in 0..n_int {
            let node = ctx.internal_nodes[i];
            let Some((c0, n)) = self.dof.y_cols(node) else {
                continue;
            };
            let m = ctx.node_mixture[node].ok_or(SolverError::Invariant(
                "mass-fraction columns on a node without a mixture",
            ))?;
            let present = &ctx.mixtures[m].present[..n];
            let y_own: Vec<S> = mode
                .mixture_y(node)
                .ok_or(SolverError::Invariant("mixture node without a composition"))?
                .to_vec();
            let mut flux = vec![S::constant(0.0); n];
            let mut has_outflow = false;
            let mut m_ref = 0.1;
            for &(j, neg) in &self.mass_incident[i] {
                let mj = x[n_int + j];
                let q = if neg { -mj } else { mj };
                let b = &ctx.branches[j];
                let up = if mj.value() >= 0.0 {
                    b.from_idx
                } else {
                    b.to_idx
                };
                m_ref = js_max(m_ref, mj.value().abs());
                if up == node {
                    has_outflow |= q.value() != 0.0;
                    for (k, &c) in present.iter().enumerate() {
                        flux[k] += q * y_own[c];
                    }
                } else {
                    for (k, &c) in present.iter().enumerate() {
                        flux[k] += q * Self::upwind_fraction(ctx, |n| mode.mixture_y(n), m, up, c)?;
                    }
                }
            }
            if let Some((t, _)) = self.tank_zone[node] {
                self.tank_species(io, x, t, &tanks[t], &y_own, present, &mut flux);
            }
            let law = ctx.volume_laws[node].as_ref();
            if let (true, Some(dt), Some(prev)) = (transient, self.dt, io.prev_state) {
                let p_curr = x[i];
                let rho_curr = self.node_density_at(io, mode, node, p_curr, x)?;
                let y_prev = ctx.mixture_y(prev, node).ok_or(SolverError::Invariant(
                    "previous state without a composition",
                ))?;
                let (m_curr, m_prev) = match law {
                    Some(law) => (
                        rho_curr * law.volume(p_curr, positions_in(x, ctx.interfaces.len())),
                        prev.node_rho[node] * law.volume_of_state(prev, node),
                    ),
                    None => {
                        let v = ctx.nodes[node].volume;
                        (rho_curr * v, prev.node_rho[node] * v)
                    }
                };
                for (k, &c) in present.iter().enumerate() {
                    r[c0 + k] = flux[k] - (m_curr * y_own[c] - m_prev * y_prev[c]) / dt;
                }
            } else if let Some(m0) = law.and_then(|l| l.sealed_mass) {
                let law = law.expect("sealed mass comes from a volume law");
                let p_curr = x[i];
                let rho_curr = self.node_density_at(io, mode, node, p_curr, x)?;
                let m_curr = rho_curr * law.volume(p_curr, positions_in(x, ctx.interfaces.len()));
                let y0 = ctx.mixture_y0[node]
                    .as_deref()
                    .ok_or(SolverError::Invariant(
                        "mixture node without an initial composition",
                    ))?;
                for (k, &c) in present.iter().enumerate() {
                    r[c0 + k] =
                        flux[k] - (m_curr * y_own[c] - S::constant(m0 * y0[c])) / SEALED_MASS_TIME;
                }
            } else if has_outflow {
                r[c0..c0 + n].copy_from_slice(&flux);
            } else {
                // The precedent of the energy row's degenerate pin: the
                // frozen state, scaled to a mass flow by the node's flow
                // scale (`h_power_ref`'s m_ref), with the mass row's sign.
                let y_pin = ctx
                    .mixture_y(io.state, node)
                    .ok_or(SolverError::Invariant("state without a composition"))?;
                for (k, &c) in present.iter().enumerate() {
                    r[c0 + k] = (S::constant(y_pin[c]) - y_own[c]) * m_ref;
                }
            }
        }
        Ok(())
    }

    /// Add the species flows of tank `t`'s exchange `ex` into its ullage of
    /// composition `y` to `flux` (the free species, of components
    /// `present`): the vapor that crosses the surface on the vapor's
    /// balance, and the ingested gas at the ullage composition out of every
    /// species.
    #[allow(clippy::too_many_arguments)]
    fn tank_species<S: Scalar>(
        &self,
        io: &KernelIo<'_>,
        x: &[S],
        t: usize,
        ex: &TankExchange<S>,
        y: &[S],
        present: &[usize],
        flux: &mut [S],
    ) {
        let Some(gas) = &io.ctx.tanks[t].gas else {
            return;
        };
        let ingestion = x[self.dof.tank_flow_cols(t)[2]];
        for (f, &c) in flux.iter_mut().zip(present) {
            if c == gas.vapor {
                *f += ex.vapor_mass;
            }
            *f -= ingestion * y[c];
        }
    }

    /// The mass balance of every internal node of a transient step at `x`,
    /// whose residual is `r`, followed by the species balances of the mixture
    /// nodes; empty in a steady solve.
    pub fn node_mass_balances(
        &self,
        io: &KernelIo<'_>,
        x: &[f64],
        r: &[f64],
    ) -> Vec<NodeMassBalance> {
        let ctx = io.ctx;
        let (true, Some(dt), Some(prev)) = (self.is_transient(io), self.dt, io.prev_state) else {
            return Vec::new();
        };
        let volume_of = |node: usize| match &ctx.volume_laws[node] {
            Some(law) => law.volume_of_state(prev, node),
            None => ctx.nodes[node].volume,
        };
        // A tank's exchange flows pass through both of its zones.  An
        // exchange that cannot be evaluated adds nothing (its rows failed
        // to evaluate, which the residual reports).
        let exchange_flow: Vec<f64> = if ctx.tanks.is_empty() {
            Vec::new()
        } else {
            let mut mode = ScalarMode::default();
            if !ctx.mixtures.is_empty() {
                mode.set_mixture_y(self.mixture_compositions(io, x));
            }
            self.tank_exchanges(io, &mut mode, x)
                .map(|ex| {
                    ex.iter()
                        .enumerate()
                        .map(|(k, e)| {
                            let [cb, cr, cg] = self.dof.tank_flow_cols(k);
                            e.evaporation.abs()
                                + x[cb].abs()
                                + x[cr].abs()
                                + x[cg].abs()
                                + e.film_mass.abs()
                        })
                        .collect()
                })
                .unwrap_or_else(|_| vec![0.0; ctx.tanks.len()])
        };
        // The same flows by species: the vapor's crossings and the ingested
        // gas, for the species gates of a tank with a gas.
        let species_flow: Vec<Option<(usize, f64, f64)>> = ctx
            .tanks
            .iter()
            .enumerate()
            .map(|(k, tank)| {
                let gas = tank.gas.as_ref()?;
                let ingestion = x[self.dof.tank_flow_cols(k)[2]].abs();
                Some((gas.vapor, exchange_flow[k] - ingestion, ingestion))
            })
            .collect();
        let mut out: Vec<NodeMassBalance> = (0..ctx.n_int)
            .map(|i| {
                let node = ctx.internal_nodes[i];
                let mut throughput = self.fuel_into_node[node].abs();
                for &(j, _) in &self.mass_incident[i] {
                    throughput += x[ctx.n_int + j].abs();
                }
                if let Some((k, _)) = self.tank_zone[node] {
                    throughput += exchange_flow[k];
                }
                NodeMassBalance {
                    imbalance: r[i].abs(),
                    throughput,
                    content_rate: prev.node_rho[node] * volume_of(node) / dt,
                }
            })
            .collect();
        if !self.dof.mixture_nodes.is_empty() {
            self.species_mass_balances(io, x, r, dt, prev, volume_of, &species_flow, &mut out);
        }
        out
    }

    /// The mass balance of every present species of every internal mixture
    /// node, appended to `out`: a free species its own row, the implied last
    /// one the mass row minus the species rows (the rows sum to the mass
    /// row); an absent species is 0 in every term and has none.  Throughput
    /// Σ |ṁ|·Y_k,up and content ρⁿ Y_kⁿ Vⁿ/Δt of that species.  A
    /// composition that cannot be read leaves the node's species out (its
    /// rows then failed to evaluate, which the residual reports).  The
    /// ullage of a tank with a gas adds its exchange: `tank_flow` gives per
    /// tank the vapor's component, the vapor's crossings and the ingested
    /// gas \[kg/s\].
    #[allow(clippy::too_many_arguments)]
    fn species_mass_balances(
        &self,
        io: &KernelIo<'_>,
        x: &[f64],
        r: &[f64],
        dt: f64,
        prev: &StepState,
        volume_of: impl Fn(usize) -> f64,
        tank_flow: &[Option<(usize, f64, f64)>],
        out: &mut Vec<NodeMassBalance>,
    ) {
        let ctx = io.ctx;
        let ys = self.mixture_compositions(io, x);
        for i in 0..ctx.n_int {
            let node = ctx.internal_nodes[i];
            let (Some((c0, n)), Some(m), Some(y_prev)) = (
                self.dof.y_cols(node),
                ctx.node_mixture[node],
                ctx.mixture_y(prev, node),
            ) else {
                continue;
            };
            let content = prev.node_rho[node] * volume_of(node) / dt;
            let mut rest = r[i];
            for (k, &c) in ctx.mixtures[m].present[..=n].iter().enumerate() {
                let imbalance = if k < n {
                    rest -= r[c0 + k];
                    r[c0 + k].abs()
                } else {
                    rest.abs()
                };
                let mut throughput = 0.0;
                for &(j, _) in &self.mass_incident[i] {
                    let mj = x[ctx.n_int + j];
                    let b = &ctx.branches[j];
                    let up = if mj >= 0.0 { b.from_idx } else { b.to_idx };
                    let Ok(yk) = Self::upwind_fraction(ctx, |n| ys[n].as_deref(), m, up, c) else {
                        continue;
                    };
                    throughput += mj.abs() * yk;
                }
                if let Some((t, _)) = self.tank_zone[node]
                    && let (Some((vapor, crossing, ingested)), Some(y)) =
                        (tank_flow[t], ys[node].as_deref())
                {
                    throughput += ingested * y[c];
                    if c == vapor {
                        throughput += crossing;
                    }
                }
                out.push(NodeMassBalance {
                    imbalance,
                    throughput,
                    content_rate: content * y_prev[c],
                });
            }
        }
    }

    /// Density of internal node `node` at the iterate: ρ(P, h) on the
    /// h-primary path, else ρ(P, T) at the frozen T.
    fn node_density_at<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        node: usize,
        p: S,
        x: &[S],
    ) -> SolverResult<S> {
        if self.use_ph[node] {
            let h = self.node_h_from_x(io, node, x)?;
            Ok(mode.ph(io, node, p, h)?.rho)
        } else {
            mode.rho_pt(io, node, p, io.state.node_t[node])
        }
    }

    /// Mass row of a variable-volume node (`solver::interfaces`): the net
    /// inflow minus (ρV − ρ_prev·V_prev)/dt with V = V(P, x).  In a steady
    /// solve a sealed chamber holds its initial mass instead of the (empty)
    /// flow balance.
    fn variable_volume_mass_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        node: usize,
        law: &VolumeLaw,
        sum: S,
        x: &[S],
    ) -> SolverResult<S> {
        let ctx = io.ctx;
        let p_curr = self.pressure_at(io, node, x);
        let positions = positions_in(x, ctx.interfaces.len());
        if let (true, Some(dt), Some(prev)) = (self.is_transient(io), self.dt, io.prev_state) {
            let rho_curr = self.node_density_at(io, mode, node, p_curr, x)?;
            let v_curr = law.volume(p_curr, positions);
            let m_prev = prev.node_rho[node] * law.volume_of_state(prev, node);
            return Ok(sum - (rho_curr * v_curr - m_prev) / dt);
        }
        match law.sealed_mass {
            Some(m0) => {
                let rho_curr = self.node_density_at(io, mode, node, p_curr, x)?;
                let v_curr = law.volume(p_curr, positions);
                Ok(sum - (rho_curr * v_curr - m0) / SEALED_MASS_TIME)
            }
            None => Ok(sum),
        }
    }

    /// The mass and energy a tank's exchange brings into its zone with
    /// `sign` +1 (ullage) or −1 (liquid) \[kg/s, W\].
    fn zone_terms<S: Scalar>(exchange: &TankExchange<S>, sign: f64) -> (S, S) {
        if sign > 0.0 {
            exchange.ullage_terms()
        } else {
            exchange.liquid_terms()
        }
    }

    /// The liquid head ρ_L·a·z at the bottom of every tank at the iterate
    /// \[Pa\], `tanks` order (empty without tanks).  A branch end at a
    /// tank's liquid zone is at the tank bottom, below the surface whose
    /// pressure the zone's column holds.
    fn tank_heads<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        x: &[S],
    ) -> SolverResult<Vec<S>> {
        let ctx = io.ctx;
        let mut out = Vec::with_capacity(ctx.tanks.len());
        for tank in &ctx.tanks {
            let l = tank.liquid;
            let p = self.pressure_at(io, l, x);
            let h = self.node_h_from_x(io, l, x)?;
            let rho = mode.ph(io, l, p, h)?.rho;
            let v_l = x[self.dof.position_col(tank.iface)] + tank.liquid_volume0;
            out.push(tank.head(rho, v_l, tank.acceleration_at(self.t)));
        }
        Ok(out)
    }

    /// The exchange of every tank at the iterate (`solver::tanks`): zone
    /// states from the iterate, surface area at the liquid volume of the
    /// state the kernel evaluates against (lagged per outer iteration).
    fn tank_exchanges<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        x: &[S],
    ) -> SolverResult<Vec<TankExchange<S>>> {
        let ctx = io.ctx;
        let mut out = Vec::with_capacity(ctx.tanks.len());
        for (k, tank) in ctx.tanks.iter().enumerate() {
            let (l, u) = (tank.liquid, tank.ullage);
            let p_liquid = self.pressure_at(io, l, x);
            let h_liquid = self.node_h_from_x(io, l, x)?;
            let p_ullage = self.pressure_at(io, u, x);
            let h_ullage = self.node_h_from_x(io, u, x)?;
            let t_liquid = mode.ph(io, l, p_liquid, h_liquid)?.t;
            let ullage = mode.ph(io, u, p_ullage, h_ullage)?;
            let t_ullage = ullage.t;
            let [cb, cr, cg] = self.dof.tank_flow_cols(k);
            let gas = match (&tank.gas, self.dof.surface_col(k)) {
                (Some(g), Some(cs)) => {
                    let y = mode
                        .mixture_y(u)
                        .ok_or(SolverError::Invariant("tank ullage without a composition"))?;
                    Some(GasZone {
                        p_gas: x[cs],
                        y_vapor: y[g.vapor],
                        y_gas: y[g.gas],
                        rho_ullage: ullage.rho,
                    })
                }
                _ => None,
            };
            let zones = ZoneStates {
                p_liquid,
                h_liquid,
                t_liquid,
                p_ullage,
                h_ullage,
                t_ullage,
                separation: x[cb],
                rain_out: x[cr],
                ingestion: x[cg],
                gas,
            };
            let area = tank.interface_area(tank.fill(io.state));
            let films = tank.films(ctx, io.state);
            out.push(tank.exchange(
                &*ctx.node_fluid[l],
                area,
                tank.acceleration_at(self.t),
                &films,
                &zones,
            )?);
        }
        Ok(out)
    }

    /// Tank rows (three per tank, opposite its separation, rain-out and
    /// gas-ingestion columns, and the diffusion row of a tank with a gas
    /// opposite its surface pressure): min(ṁ_b, −x_L·m_L/Δt),
    /// min(ṁ_r, (x_U − 1)·m_U/Δt) and
    /// min(ṁ_g, max(ṁ_g − ṁ_out, (V_L − V_min)·ρ_L/Δt)) \[kg/s\], with ṁ_out
    /// the liquid zone's outflow and m/Δt the zone's step-start mass over the step (over
    /// [`SEALED_MASS_TIME`] without a step) and ρ_L its step-start density.
    fn tank_rows<S: DropScalar>(
        &self,
        io: &KernelIo<'_>,
        x: &[S],
        r: &mut [S],
        tanks: &[TankExchange<S>],
    ) {
        let ctx = io.ctx;
        let rate = |node: usize| {
            let (state, time) = match (io.prev_state, self.dt) {
                (Some(prev), Some(dt)) => (prev, dt),
                _ => (io.state, SEALED_MASS_TIME),
            };
            let v = ctx.volume_laws[node]
                .as_ref()
                .map_or(ctx.nodes[node].volume, |law| {
                    law.volume_of_state(state, node)
                });
            (state.node_rho[node] * v / time, state.node_rho[node] / time)
        };
        for (k, tank) in ctx.tanks.iter().enumerate() {
            let [cb, cr, cg] = self.dof.tank_flow_cols(k);
            let ex = &tanks[k];
            let (liquid, liquid_density) = rate(tank.liquid);
            r[cb] = ncp_row(x[cb], -ex.x_liquid, liquid);
            r[cr] = match ex.x_ullage {
                Some(x_u) => ncp_row(x[cr], x_u - 1.0, rate(tank.ullage).0),
                // No condensate above the critical temperature.
                None => x[cr],
            };
            if let (Some(cs), Some(d)) = (self.dof.surface_col(k), ex.diffusion) {
                r[cs] = d;
            }
            let gap = x[self.dof.position_col(tank.iface)] - tank.x_lower;
            let outflow = Self::outflow(io, tank.liquid, x);
            r[cg] = box_ncp_row(x[cg], outflow, gap, liquid_density);
        }
    }

    /// Interface rows (one per interface, opposite its displacement column):
    /// the force balance of `SolverInterface::evaluate` \[Pa\].
    fn interface_rows<S: DropScalar>(&self, io: &KernelIo<'_>, x: &[S], r: &mut [S]) {
        let ctx = io.ctx;
        let history = self.interface_history(io);
        for (k, itf) in ctx.interfaces.iter().enumerate() {
            let col = self.dof.position_col(k);
            let p_from = self.pressure_at(io, itf.from_idx, x);
            let p_to = self.pressure_at(io, itf.to_idx, x);
            r[col] = itf.evaluate(x[col], p_from, p_to, history(k)).residual;
        }
    }

    /// The previous-step kinematics of interface `k` (`None` in a steady
    /// solve).
    fn interface_history<'s>(
        &self,
        io: &KernelIo<'s>,
    ) -> impl Fn(usize) -> Option<InterfaceHistory> + 's {
        let step = match (self.is_transient(io), self.dt, io.prev_state) {
            (true, Some(dt), Some(prev)) => Some((dt, prev)),
            _ => None,
        };
        move |k| {
            step.map(|(dt, prev)| InterfaceHistory {
                dt,
                x_prev: prev.iface_x[k],
                v_prev: prev.iface_v[k],
            })
        }
    }

    /// Upwind momentum-flux face pass (momentumFlux with the upwind scheme):
    /// the exit-face velocity of every areal branch, and the branches feeding
    /// each donor node.
    fn upwind_face_pass<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        x: &[S],
        mode: &mut M,
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let n_int = ctx.n_int;
        let n_branch = ctx.n_branch;
        // ---- Upwind momentum-flux face pass ----
        // ONE exit-face velocity per areal branch, shared between its own
        // momentum row and the rows of the branches it feeds, so the flux
        // differences telescope exactly along a chain.  The exit-face density
        // is MUSCL-limited: donor value plus half a van Albada-limited slope,
        // clamped between the two node densities.  Faces without an upstream
        // areal branch use the plain downwind density.
        let face_pass = ctx.momentum_flux && self.upwind_flux;
        if face_pass {
            sc.u_face.clear();
            sc.u_face.resize(n_branch, S::constant(0.0));
            sc.rho_don.clear();
            sc.rho_don.resize(n_branch, S::constant(0.0));
            sc.feeders.resize_with(n_branch, Vec::new);
            for j in 0..n_branch {
                sc.feeders[j].clear();
                if !self.upwind_eligible[j] {
                    continue;
                }
                let b = &ctx.branches[j];
                let mdot_j = x[n_int + j];
                let a_in = area_or_nan(b.component.as_ref());
                let a_out = b.component.area_out().unwrap_or(a_in);
                let donor = if mdot_j.value() >= 0.0 {
                    b.from_idx
                } else {
                    b.to_idx
                };
                let p_don = self.pressure_at(io, donor, x);
                sc.rho_don[j] = match self.drawn_outflow(io, mode, j, donor, x)? {
                    Some(d) => d.rho,
                    None => self.rho_at_node(
                        io,
                        mode,
                        donor,
                        p_don,
                        if mdot_j.value() >= 0.0 { a_in } else { a_out },
                        mdot_j,
                        x,
                    )?,
                };
                for &i in &self.areal_incident[donor] {
                    if i == j {
                        continue;
                    }
                    let mi = x[n_int + i].value();
                    if !(mi.abs() > 0.0) {
                        continue;
                    }
                    let bi = &ctx.branches[i];
                    let flows_in = if mi >= 0.0 {
                        bi.to_idx == donor
                    } else {
                        bi.from_idx == donor
                    };
                    if flows_in {
                        sc.feeders[j].push(i);
                    }
                }
            }
            for j in 0..n_branch {
                if !self.upwind_eligible[j] {
                    continue;
                }
                let b = &ctx.branches[j];
                let mdot_j = x[n_int + j];
                let a_in = area_or_nan(b.component.as_ref());
                let a_out = b.component.area_out().unwrap_or(a_in);
                let dwn = if mdot_j.value() >= 0.0 {
                    b.to_idx
                } else {
                    b.from_idx
                };
                let exit_a = if mdot_j.value() >= 0.0 { a_out } else { a_in };
                let p_dwn = self.pressure_at(io, dwn, x);
                let rho_dwn = self.rho_at_node(io, mode, dwn, p_dwn, exit_a, mdot_j, x)?;
                let mut rho_face = rho_dwn;
                if !sc.feeders[j].is_empty() {
                    let rho_don = sc.rho_don[j];
                    let mut sum_m = S::constant(0.0);
                    let mut sum_m_rho = S::constant(0.0);
                    for &i in &sc.feeders[j] {
                        let am = sign_abs(x[n_int + i]);
                        sum_m += am;
                        sum_m_rho += am * sc.rho_don[i];
                    }
                    let d_up = rho_don - sum_m_rho / sum_m;
                    let d_dn = rho_dwn - rho_don;
                    let phi = if d_up.value() * d_dn.value() > 0.0 {
                        (d_up * d_dn * (d_up + d_dn)) / (d_up * d_up + d_dn * d_dn)
                    } else {
                        S::constant(0.0)
                    };
                    let unclamped = rho_don + phi * 0.5;
                    rho_face = if S::HAS_DERIVATIVE {
                        let (lo, hi) = if rho_don.value() <= rho_dwn.value() {
                            (rho_don, rho_dwn)
                        } else {
                            (rho_dwn, rho_don)
                        };
                        if unclamped.value() < lo.value() {
                            lo
                        } else if unclamped.value() > hi.value() {
                            hi
                        } else {
                            unclamped
                        }
                    } else {
                        let lo = js_min(rho_don.value(), rho_dwn.value());
                        let hi = js_max(rho_don.value(), rho_dwn.value());
                        S::constant(js_min(hi, js_max(lo, unclamped.value())))
                    };
                }
                sc.u_face[j] = sign_abs(mdot_j) / (rho_face * exit_a);
            }
        }
        Ok(())
    }

    /// Momentum rows (one per branch, opposite the ṁ columns).  The generic
    /// row is the pressure balance P_from − P_to − ΔP(ṁ) − accel − inertia;
    /// flow sources, orifices (with an isentropic exponent), cavitating
    /// venturis and regulators replace it with their own closure.
    fn momentum_rows<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        x: &[S],
        mode: &mut M,
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let n_int = ctx.n_int;
        let t = self.t;
        let heads = self.tank_heads(io, mode, x)?;
        for j in 0..ctx.n_branch {
            let b = &ctx.branches[j];
            let row = n_int + j;
            let mdot = x[row];
            let mut p_from = self.pressure_at(io, b.from_idx, x);
            let mut p_to = self.pressure_at(io, b.to_idx, x);
            if !heads.is_empty() {
                for (k, tank) in ctx.tanks.iter().enumerate() {
                    if b.from_idx == tank.liquid {
                        p_from += heads[k];
                    }
                    if b.to_idx == tank.liquid {
                        p_to += heads[k];
                    }
                }
            }

            if b.closure == MomentumClosure::FlowSource {
                r[row] = mdot - b.flow_source()?.get_mdot(t);
                continue;
            }
            // A shut valve passes no flow (`BranchComponent::closed`).
            if b.component.closed(t) {
                r[row] = mdot;
                continue;
            }

            let up = self.upstream_state(io, mode, j, x)?;
            if self.closure_momentum_row(io, mode, j, &up, p_from, p_to, x, r, sc)? {
                continue;
            }
            r[row] = self.pressure_balance_row(io, mode, j, &up, p_from, p_to, x, sc)?;
        }
        Ok(())
    }

    /// The state of the fluid at the pressure-upstream end of branch `j`, as
    /// the momentum row needs it.
    fn upstream_state<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        x: &[S],
    ) -> SolverResult<UpstreamState<S>> {
        let ctx = io.ctx;
        let state = io.state;
        let b = &ctx.branches[j];
        let mdot = x[ctx.n_int + j];
        let comp = b.component.as_ref();
        let up_node = if mdot.value() >= 0.0 {
            b.from_idx
        } else {
            b.to_idx
        };
        let down_node = if mdot.value() >= 0.0 {
            b.to_idx
        } else {
            b.from_idx
        };
        let up_p = self.pressure_at(io, up_node, x);
        // A restriction's flow law is Bernoulli from the state that enters
        // its vena contracta, so it takes the upstream node's density,
        // whatever lies downstream of the jet.  Simoneau (NASA TM X-71760,
        // 1975) defines the sharp-edged orifice discharge coefficient as
        // G/√(2ρ₀(P₀ − P_b)) with the upstream ρ₀; the choked-flow report's
        // orifice closure at that density reproduces his subcooled LN₂ data
        // within −6.1 % to +1.3 % at C_d = 0.61.
        let restriction = matches!(b.closure, MomentumClosure::Orifice | MomentumClosure::Valve);
        let mut rho: S;
        let rho_upstream: f64;
        let mu: S;
        let up_t: f64;
        if self.use_ph[up_node] {
            if let Some(d) = self.drawn_state(io, mode, j, up_node, mdot.value() >= 0.0, x)? {
                rho = d.rho;
                mu = d.mu;
                up_t = d.t.value();
            } else {
                let up_h = self.node_h_from_x(io, up_node, x)?;
                let ph_up = mode.ph(io, up_node, up_p, up_h)?;
                rho = ph_up.rho;
                mu = ph_up.mu;
                up_t = ph_up.t.value();
            }
            rho_upstream = rho.value();
            if self.use_coupled_h && ctx.kinetic_energy && !self.junction_inlet[j] && !restriction {
                // Friction ΔP ∝ ∫G²/ρ dx: the harmonic mean of the endpoint
                // densities integrates 1/ρ to second order.  Junction inlet
                // branches keep the pure upstream (reactant) density, and
                // restrictions the upstream density.
                let down_p = self.pressure_at(io, down_node, x);
                let down_h = self.node_h_from_x(io, down_node, x)?;
                let rho_down = mode.ph(io, down_node, down_p, down_h)?.rho;
                if rho.value() > 0.0 && rho_down.value() > 0.0 {
                    rho = (rho.recip() + rho_down.recip()).rdiv(2.0);
                }
            }
        } else {
            let mut t_up = state.node_t[up_node];
            let bf = &ctx.node_fluid[up_node];
            let df = &ctx.node_fluid[down_node];
            let a_up = if mdot.value() >= 0.0 {
                comp.area()
            } else {
                comp.area_out().or_else(|| comp.area())
            };
            if self.compressible_ke
                && !ctx.has_species
                && !restriction
                && let (Some(rb), Some(gb), Some(rd), Some(gd), Some(a_up)) = (
                    bf.gas_constant(),
                    bf.gamma(),
                    df.gas_constant(),
                    df.gamma(),
                    a_up,
                )
                && a_up > 0.0
            {
                let down_p = self.pressure_at(io, down_node, x);
                let ts = Self::static_t_from_stag(
                    self.node_stag_t(io, up_node),
                    up_p,
                    mdot,
                    a_up,
                    rb,
                    gb,
                );
                t_up = ts.value();
                let rho_up = up_p / (ts * rb);
                rho_upstream = rho_up.value();
                let a_down = if mdot.value() >= 0.0 {
                    comp.area_out().or_else(|| comp.area()).unwrap_or(f64::NAN)
                } else {
                    area_or_nan(comp)
                };
                let ts_down = Self::static_t_from_stag(
                    self.node_stag_t(io, down_node),
                    down_p,
                    mdot,
                    a_down,
                    rd,
                    gd,
                );
                let rho_down = down_p / (ts_down * rd);
                rho = (rho_up.recip() + rho_down.recip()).rdiv(2.0);
                mu = mode.mu_pt(io, up_node, up_p, t_up)?;
            } else {
                rho = mode.rho_pt(io, up_node, up_p, t_up)?;
                rho_upstream = rho.value();
                mu = mode.mu_pt(io, up_node, up_p, t_up)?;
            }
            up_t = t_up;
        }

        // Elevation change: average of upstream and downstream density
        // (natural circulation with thermally expanding liquids).
        // Junction inlet branches keep the upstream reactant density.
        if comp.elevation_change() != 0.0 && !self.junction_inlet[j] {
            let down_p = self.pressure_at(io, down_node, x);
            let rho_down = if self.use_ph[down_node] {
                let down_h = self.node_h_from_x(io, down_node, x)?;
                mode.ph(io, down_node, down_p, down_h)?.rho
            } else {
                mode.rho_pt(io, down_node, down_p, state.node_t[down_node])?
            };
            rho = (rho + rho_down) * 0.5;
        }
        Ok(UpstreamState {
            up_node,
            up_p,
            rho,
            rho_upstream,
            mu,
            up_t,
        })
    }

    /// Momentum row of a branch with its own closure (orifice with κ,
    /// cavitating venturi, regulator, or a component without a dual pressure
    /// drop on the dual path).  Returns false when the branch uses the generic
    /// pressure-balance row.
    ///
    /// On the dual path the closures that call value-only property code leave
    /// the row to the finite-difference patch (`mark_fd`) over the touching
    /// columns.
    #[allow(clippy::too_many_arguments)]
    fn closure_momentum_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        up: &UpstreamState<S>,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<bool> {
        let ctx = io.ctx;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let comp = b.component.as_ref();
        match b.closure {
            MomentumClosure::Orifice => {
                let o = b.orifice()?;
                if self.two_phase_restriction_row(
                    io,
                    mode,
                    j,
                    o.cd * o.area,
                    p_from,
                    p_to,
                    x,
                    r,
                    sc,
                )? || self.orifice_row(io, mode, j, up, p_from, p_to, x, r, sc)?
                {
                    return Ok(true);
                }
            }
            MomentumClosure::Valve => {
                let cd_a = b.valve()?.effective_cd_a(self.t);
                if self.two_phase_restriction_row(io, mode, j, cd_a, p_from, p_to, x, r, sc)? {
                    return Ok(true);
                }
            }
            MomentumClosure::CavitatingVenturi => {
                self.cavitating_venturi_row(io, mode, j, up, p_from, p_to, x, r, sc)?;
                return Ok(true);
            }
            MomentumClosure::Regulator => {
                self.regulator_row(io, mode, j, up, p_from, p_to, x, r, sc)?;
                return Ok(true);
            }
            MomentumClosure::Injector | MomentumClosure::Nozzle => {
                self.mass_flow_law_row(io, mode, j, p_from, p_to, x, r, sc)?;
                return Ok(true);
            }
            MomentumClosure::Turbine | MomentumClosure::Compressor => {
                self.turbomachine_row(io, mode, j, p_from, p_to, x, r, sc)?;
                return Ok(true);
            }
            _ => {}
        }

        // Components without a dual pressure drop: scalar value, FD per
        // column (dual path).
        if S::HAS_DERIVATIVE && !comp.supports_dual() {
            sc.cols.clear();
            sc.cols.push(row);
            self.dof
                .cols_for_node(b.from_idx, self.use_ph[b.from_idx], &mut sc.cols);
            self.dof
                .cols_for_node(b.to_idx, self.use_ph[b.to_idx], &mut sc.cols);
            mode.mark_fd(row, &sc.cols);
            r[row] = S::constant(0.0);
            return Ok(true);
        }
        Ok(false)
    }

    /// Momentum row of a restriction (orifice, valve) of effective area
    /// `cd_a` whose pressure-upstream node is two-phase: the
    /// homogeneous-equilibrium law ṁ = C_d A·G(P_lo), choked at G*
    /// ([`hem_mass_flux`]), in the pressure units of
    /// [`flow_law_residual_pa`].  Its partials come from the isentrope
    /// ([`hem_mass_flux_with_partials`]), so the dual path is exact; a failed
    /// partial evaluation leaves the row to the finite-difference patch.
    /// False when the node is not two-phase.
    #[allow(clippy::too_many_arguments)]
    fn two_phase_restriction_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        cd_a: f64,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<bool> {
        let ctx = io.ctx;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let from_is_high = p_from.value() >= p_to.value();
        let (hi, p_hi, p_lo) = if from_is_high {
            (b.from_idx, p_from, p_to)
        } else {
            (b.to_idx, p_to, p_from)
        };
        if !self.use_ph[hi] || !two_phase_restriction_inlet(ctx, io.state, hi) {
            return Ok(false);
        }
        // A mixture node expands at the iterate's composition, held frozen
        // along the isentrope (the components neither react nor dissolve
        // in one another, `fluids::real_mixture`); its condensable
        // components stay in phase equilibrium with their vapor.  The law
        // carries no composition partial: on the dual path the row is left
        // to the finite-difference patch over the node's columns, mass
        // fractions included, as the mixture nozzle's is.
        let mixture_y: Option<Vec<f64>> = ctx.node_mixture[hi].and(
            mode.mixture_y(hi)
                .map(|y| y.iter().map(|v| v.value()).collect()),
        );
        if S::HAS_DERIVATIVE && mixture_y.is_some() {
            self.mark_law_fd(io, mode, j, sc);
            r[row] = S::constant(0.0);
            return Ok(true);
        }
        let fluid = &self.fluid_at_iterate(io, mode, hi)?;
        // A drawing end feeds the restriction its saturated phase; the
        // isentrope then starts on the saturation line.
        let (h, rho_hi) = match self.drawn_state(io, mode, j, hi, from_is_high, x)? {
            Some(d) => (d.h, d.rho),
            None => {
                let h = self.node_h_from_x(io, hi, x)?;
                (h, mode.ph(io, hi, p_hi, h)?.rho)
            }
        };
        let mut inputs = vec![p_hi.value(), h.value(), p_lo.value()];
        if let Some(y) = &mixture_y {
            inputs.extend_from_slice(y);
        }
        let memo = self.flow_memo.get_mut();
        let m_exp = if S::HAS_DERIVATIVE {
            match memo.value_with_partials(j, &inputs, || {
                hem_mass_flux_with_partials(&**fluid, inputs[0], inputs[1], inputs[2])
            }) {
                Ok((g, d)) => lift(
                    g * cd_a,
                    [d[0] * cd_a, d[1] * cd_a, d[2] * cd_a],
                    [p_hi, h, p_lo],
                ),
                Err(_) => {
                    self.mark_law_fd(io, mode, j, sc);
                    r[row] = S::constant(0.0);
                    return Ok(true);
                }
            }
        } else {
            let g = memo.value(j, &inputs, || {
                hem_mass_flux(&**fluid, inputs[0], inputs[1], inputs[2])
            })?;
            S::constant(g * cd_a)
        };
        r[row] = flow_law_residual_pa(cd_a, x[row], m_exp, from_is_high, rho_hi);
        Ok(true)
    }

    /// Orifice momentum row when the node has an isentropic exponent κ
    /// (compressible closure).  The closure is evaluated at the
    /// PRESSURE-upstream node.  False (no κ) leaves the generic Bernoulli row.
    #[allow(clippy::too_many_arguments)]
    fn orifice_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        up: &UpstreamState<S>,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<bool> {
        let ctx = io.ctx;
        let state = io.state;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let mdot = x[row];
        let UpstreamState {
            up_node,
            rho_upstream,
            up_t,
            ..
        } = *up;
        // The closure is evaluated at the PRESSURE-upstream node and
        // the expected flow is signed by sgn(P_from − P_to); the row's
        // root is ṁ = sgn(ΔP)·ṁ_exp(P_hi, P_lo, ρ_hi, κ_hi) (written in
        // pressure units by `residual_pa`).  No κ → fall through to the
        // Bernoulli ΔP row (Y = 1, analytic Jacobian).
        let from_is_high = p_from.value() >= p_to.value();
        let hi_node = if from_is_high { b.from_idx } else { b.to_idx };
        let p_hi = if from_is_high {
            p_from.value()
        } else {
            p_to.value()
        };
        let mut hi_rho = rho_upstream;
        let mut hi_t = up_t;
        if hi_node != up_node {
            if let Some(d) = self.drawn_state(io, mode, j, hi_node, from_is_high, x)? {
                hi_rho = d.rho.value();
                hi_t = d.t.value();
            } else if self.use_ph[hi_node] {
                let p = self.pressure_at(io, hi_node, x);
                let h = self.node_h_from_x(io, hi_node, x)?;
                let ph = mode.ph(io, hi_node, p, h)?;
                hi_rho = ph.rho.value();
                hi_t = ph.t.value();
            } else {
                hi_t = state.node_t[hi_node];
                hi_rho = ScalarMode::default().rho_pt(io, hi_node, p_hi, hi_t)?;
            }
        }
        let kappa = if ctx.has_species
            && let Some(mix) = &ctx.mixture_fluid
        {
            let y = state.node_y[hi_node]
                .as_deref()
                .cloned()
                .unwrap_or_default();
            Some(mix.gamma_mix(p_hi, hi_t, &y))
        } else {
            // A PT flash at Tsat fails inside the two-phase dome; that
            // ρ is the HEM mixture density.  Two-phase nodes keep
            // Y = 1: a(P, Tsat) is a saturation-line endpoint, not a
            // mixture isentropic exponent.
            match state.quality(hi_node) {
                Some(q) if q > 0.0 && q < 1.0 => None,
                _ if ctx.node_mixture[hi_node].is_some() => {
                    // The frozen-composition sound speed of the Dalton state
                    // (design §1.3), κ = a²ρ/P as `orifice_kappa` forms it.
                    let fluid = self.fluid_at_iterate(io, mode, hi_node)?;
                    orifice_kappa(&*fluid, p_hi, hi_t, hi_rho)
                }
                _ => orifice_kappa(&*ctx.node_fluid[hi_node], p_hi, hi_t, hi_rho),
            }
        };
        if kappa.is_some() {
            if S::HAS_DERIVATIVE {
                sc.cols.clear();
                sc.cols.push(row);
                self.dof
                    .cols_for_node(b.from_idx, self.use_ph[b.from_idx], &mut sc.cols);
                self.dof
                    .cols_for_node(b.to_idx, self.use_ph[b.to_idx], &mut sc.cols);
                mode.mark_fd(row, &sc.cols);
                r[row] = S::constant(0.0);
            } else {
                let o = b.orifice()?;
                r[row] = S::constant(o.residual_pa(
                    mdot.value(),
                    p_from.value(),
                    p_to.value(),
                    hi_rho,
                    kappa,
                ));
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Cavitating-venturi momentum row: ṁ − ṁ_choked(P_up, T_up).
    #[allow(clippy::too_many_arguments)]
    fn cavitating_venturi_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        up: &UpstreamState<S>,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let mdot = x[row];
        let UpstreamState {
            up_p,
            up_t,
            up_node,
            ..
        } = *up;
        // A mixture upstream at the iterate's composition.
        let bf = &if ctx.node_mixture[up_node].is_some() {
            self.fluid_at_iterate(io, mode, up_node)?
        } else {
            ctx.branch_fluid[j].clone()
        };
        if !bf.has_vapor_pressure() {
            // A mixture without a single condensable component has no
            // vapor pressure to cavitate at: its error names the cause.
            if ctx.node_mixture[up_node].is_some() {
                bf.vapor_pressure(up_t)?;
            }
            r[row] = mdot; // should not happen if validation is correct
        } else if S::HAS_DERIVATIVE {
            // Cavitation closure calls saturationPressure + density
            // (PT flashes): value-only, patch the touching columns.
            sc.cols.clear();
            sc.cols.push(row);
            self.dof.cols_for_node(b.from_idx, true, &mut sc.cols);
            self.dof.cols_for_node(b.to_idx, true, &mut sc.cols);
            mode.mark_fd(row, &sc.cols);
            r[row] = S::constant(0.0);
        } else {
            let down_p = if mdot.value() >= 0.0 { p_to } else { p_from };
            let cv = b.cavitating_venturi()?;
            let expected = cv.mass_flow(up_p.value(), down_p.value(), up_t, &**bf)?;
            r[row] = mdot - expected;
        }
        Ok(())
    }

    /// Momentum row of a branch whose component imposes a mass-flow law
    /// ṁ(P_hi, state_hi, P_lo) evaluated from the PRESSURE-upstream node
    /// (injector, nozzle): `ṁ − sgn(P_from − P_to)·ṁ_law`.  The ideal-gas
    /// nozzle law is closed form and differentiated exactly; the real-fluid
    /// laws flash along the isentrope (value-only) and leave the row to the
    /// finite-difference patch.
    #[allow(clippy::too_many_arguments)]
    fn mass_flow_law_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let state = io.state;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let mdot = x[row];
        let from_is_high = p_from.value() >= p_to.value();
        let (hi, p_hi, p_lo) = if from_is_high {
            (b.from_idx, p_from, p_to)
        } else {
            (b.to_idx, p_to, p_from)
        };
        let sign = if from_is_high { 1.0 } else { -1.0 };
        // A mixture chamber at the iterate's composition.
        let fluid = &self.fluid_at_iterate(io, mode, hi)?;
        let mixture_y: Option<Vec<f64>> = ctx.node_mixture[hi].and(
            mode.mixture_y(hi)
                .map(|y| y.iter().map(|v| v.value()).collect()),
        );
        if b.closure == MomentumClosure::Nozzle
            && let (Some(gas_r), Some(gamma)) = (fluid.gas_constant(), fluid.gamma())
        {
            let t_ref = state.node_t[hi];
            let c = IdealChamber {
                t0: t_ref,
                gamma,
                r: gas_r,
            };
            let law = b.nozzle()?.ideal_mass_flow(&c, p_hi, p_lo);
            // On the coupled [P, ṁ, h] path the chamber temperature follows
            // the iterate's enthalpy: ṁ ∝ 1/√T₀ at fixed p₀.
            let law = if self.use_ph[hi] {
                let h = self.node_h_from_x(io, hi, x)?;
                let t0 = mode.ph(io, hi, p_hi, h)?.t;
                law * (t0.rdiv(t_ref)).sqrt()
            } else {
                law
            };
            r[row] = mdot - law * sign;
            return Ok(());
        }
        if S::HAS_DERIVATIVE {
            // The real-fluid nozzle on the statePH path is differentiated
            // exactly (`Nozzle::real_mass_flow_with_partials`, the scalar
            // path's value); the injector's closures are value-only, and so
            // is a mixture chamber's flow, whose composition partial the
            // nozzle does not carry.
            if b.closure == MomentumClosure::Nozzle && self.use_ph[hi] && mixture_y.is_none() {
                let h = match self.drawn_state(io, mode, j, hi, from_is_high, x)? {
                    Some(d) => d.h,
                    None => self.node_h_from_x(io, hi, x)?,
                };
                let inputs = [p_hi.value(), h.value(), p_lo.value()];
                let nozzle = b.nozzle()?;
                let memo = self
                    .flow_memo
                    .get_mut()
                    .value_with_partials(j, &inputs, || {
                        nozzle
                            .real_mass_flow_with_partials(&**fluid, inputs[0], inputs[1], inputs[2])
                    });
                if let Ok((v, d)) = memo {
                    r[row] = mdot - lift(v, d, [p_hi, h, p_lo]) * sign;
                    return Ok(());
                }
            }
            self.mark_law_fd(io, mode, j, sc);
            r[row] = S::constant(0.0);
            return Ok(());
        }
        let p1 = p_hi.value();
        let drawn = self.drawn_state(io, mode, j, hi, from_is_high, x)?;
        let (h1, rho1, t1) = if let Some(d) = drawn {
            (d.h.value(), d.rho.value(), d.t.value())
        } else if self.use_ph[hi] {
            let h = self.node_h_from_x(io, hi, x)?.value();
            let st = safe_state_ph(&**fluid, p1, h)?;
            (h, st.rho, st.t)
        } else {
            let t = state.node_t[hi];
            let st = fluid.state_pt(p1, t)?;
            (st.h, st.rho, t)
        };
        let p_out = p_lo.value();
        let memo = self.flow_memo.get_mut();
        let law = if b.closure == MomentumClosure::Injector {
            let injector = b.injector()?;
            let inlet = InjectorInlet {
                p: p1,
                h: h1,
                rho: rho1,
                t: t1,
            };
            // A mixture inlet's flow also depends on its composition, and
            // its vapor pressure is that of its single condensable
            // component: a mixture without one fails with that cause.
            let mut key = vec![p1, h1, rho1, t1, p_out];
            if let Some(y) = &mixture_y {
                if !fluid.has_vapor_pressure() {
                    fluid.vapor_pressure(t1)?;
                }
                key.extend_from_slice(y);
            }
            memo.value(j, &key, || injector.mass_flow(&inlet, p_out, &**fluid))?
        } else {
            let nozzle = b.nozzle()?;
            // A mixture chamber's flow also depends on its composition.
            let mut key = vec![p1, h1, p_out];
            if let Some(y) = &mixture_y {
                key.extend_from_slice(y);
            }
            memo.value(j, &key, || nozzle.real_mass_flow(&**fluid, p1, h1, p_out))?
        };
        r[row] = mdot - S::constant(law * sign);
        Ok(())
    }

    /// Leave the momentum row of mass-flow-law branch `j` to the
    /// finite-difference patch over the columns of its two end nodes.
    fn mark_law_fd<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        sc: &mut FaceScratch<S>,
    ) {
        let b = &io.ctx.branches[j];
        let row = io.ctx.n_int + j;
        sc.cols.clear();
        sc.cols.push(row);
        self.dof
            .cols_for_node(b.from_idx, self.use_ph[b.from_idx], &mut sc.cols);
        self.dof
            .cols_for_node(b.to_idx, self.use_ph[b.to_idx], &mut sc.cols);
        mode.mark_fd(row, &sc.cols);
    }

    /// Total temperature of `node` at the iterate: from its enthalpy on the
    /// statePH path, else the frozen node temperature.
    fn iterate_temperature<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        node: usize,
        p: S,
        x: &[S],
    ) -> SolverResult<S> {
        if self.use_ph[node] {
            let h = self.node_h_from_x(io, node, x)?;
            Ok(mode.ph(io, node, p, h)?.t)
        } else {
            Ok(S::constant(io.state.node_t[node]))
        }
    }

    /// Partials of the isentropic Δh of mixture node `node` at composition
    /// `y` along each free mass fraction, the direction e_k − e_N that keeps
    /// Σ Y = 1, as the Newton unknowns Y_1 … Y_{N−1} with Y_N implied
    /// (`dof_map`).  The (p, s) flash has no composition partial of its
    /// own, so each is a one-sided difference of the mass-fraction column's
    /// step `MASS_FRACTION_FD_STEP`, toward the interior of the simplex.  At
    /// the flash tolerance (1e-13 relative) the difference carries about
    /// 1e-7 of noise.  `dh` is the value at `y`; `inputs` is
    /// `[p_in, h_in, p_out, …]`.
    fn isentrope_composition_partials(
        io: &KernelIo<'_>,
        node: usize,
        y: &[f64],
        inputs: &[f64],
        dh: f64,
    ) -> SolverResult<Vec<f64>> {
        let ctx = io.ctx;
        let m = ctx.node_mixture[node]
            .ok_or(SolverError::Invariant("composition partial of a pure node"))?;
        let last = y.len() - 1;
        let mut g = Vec::with_capacity(last);
        for k in 0..last {
            let step = if y[last] >= MASS_FRACTION_FD_STEP {
                MASS_FRACTION_FD_STEP
            } else {
                -MASS_FRACTION_FD_STEP
            };
            let mut yk = y.to_vec();
            yk[k] += step;
            yk[last] -= step;
            let f = ctx.mixtures[m].mixture.at_composition(&yk)?;
            let v = real_isentropic_dh(&f, inputs[0], inputs[1], inputs[2])?;
            g.push((v - dh) / step);
        }
        Ok(g)
    }

    /// The mass fractions of mixture node `node` at the iterate (values),
    /// `None` for a node of a pure fluid.
    fn iterate_y_values<S: DropScalar, M: Mode<S>>(
        io: &KernelIo<'_>,
        mode: &M,
        node: usize,
    ) -> Option<Vec<f64>> {
        io.ctx.node_mixture[node]
            .and(mode.mixture_y(node))
            .map(|y| y.iter().map(|v| v.value()).collect())
    }

    /// The fluid model of `node` at the iterate: the composition adapter at
    /// the iterate's Y (values) for a mixture node, else `node_fluid`.  For
    /// the value-only closures, whose dual-path entries are FD-patched over
    /// the node's columns, mass fractions included.
    fn fluid_at_iterate<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &M,
        node: usize,
    ) -> SolverResult<crate::components::SharedFluid> {
        let ctx = io.ctx;
        let Some(m) = ctx.node_mixture[node] else {
            return Ok(ctx.node_fluid[node].clone());
        };
        let y: Vec<f64> = mode
            .mixture_y(node)
            .ok_or(SolverError::Invariant("mixture node without a composition"))?
            .iter()
            .map(|v| v.value())
            .collect();
        Ok(std::sync::Arc::new(
            ctx.mixtures[m].mixture.at_composition(&y)?,
        ))
    }

    /// Turbine and compressor momentum rows: the machine's mass-flow law.
    /// A compressor delivers from → to at `ṁ_map(P_from, T_from, P_to/P_from,
    /// N)`; a turbine passes flow from its high-pressure side,
    /// `ṁ − sgn(P_from − P_to)·ṁ_turbine(P_hi, T_hi, P_lo, N)`.  Map and
    /// ellipse laws are differentiated exactly; the real-fluid nozzle law is
    /// value-only and FD-patched.
    #[allow(clippy::too_many_arguments)]
    fn turbomachine_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let mdot = x[row];
        if b.closure == MomentumClosure::Compressor {
            let t = self.iterate_temperature(io, mode, b.from_idx, p_from, x)?;
            let pt = b
                .compressor()?
                .operating_point(&MachineInlet { p: p_from, t }, p_to);
            r[row] = mdot - pt.mdot;
            return Ok(());
        }
        let from_is_high = p_from.value() >= p_to.value();
        let (hi, p_hi, p_lo) = if from_is_high {
            (b.from_idx, p_from, p_to)
        } else {
            (b.to_idx, p_to, p_from)
        };
        let sign = if from_is_high { 1.0 } else { -1.0 };
        let turbine = b.turbine()?;
        // A mixture inlet expands at the iterate's composition.
        let fluid = &self.fluid_at_iterate(io, mode, hi)?;
        let gas = ideal_gas(&**fluid);
        if gas.is_none() && matches!(turbine.flow, TurbineFlow::Nozzle(_)) {
            let h = self.node_h_from_x(io, hi, x)?;
            let mut inputs = vec![p_hi.value(), h.value(), p_lo.value()];
            let mixture_y = Self::iterate_y_values(io, mode, hi);
            // The law carries no composition partial: on the dual path a
            // mixture inlet's row is left to the finite-difference patch
            // over the node's columns, mass fractions included.
            if let Some(y) = &mixture_y {
                if S::HAS_DERIVATIVE {
                    self.mark_law_fd(io, mode, j, sc);
                    r[row] = S::constant(0.0);
                    return Ok(());
                }
                inputs.extend_from_slice(y);
            }
            let memo = self.flow_memo.get_mut();
            if S::HAS_DERIVATIVE {
                match memo.value_with_partials(j, &inputs, || {
                    turbine
                        .real_nozzle_flow_with_partials(&**fluid, inputs[0], inputs[1], inputs[2])
                }) {
                    Ok((v, d)) => r[row] = mdot - lift(v, d, [p_hi, h, p_lo]) * sign,
                    Err(_) => {
                        self.mark_law_fd(io, mode, j, sc);
                        r[row] = S::constant(0.0);
                    }
                }
            } else {
                let law = memo.value(j, &inputs, || {
                    turbine.real_nozzle_flow(&**fluid, inputs[0], inputs[1], inputs[2])
                })?;
                r[row] = mdot - S::constant(law * sign);
            }
            return Ok(());
        }
        let t = self.iterate_temperature(io, mode, hi, p_hi, x)?;
        let pt = turbine.operating_point(&MachineInlet { p: p_hi, t }, p_lo, S::constant(0.0), gas);
        r[row] = mdot - pt.mdot * sign;
        Ok(())
    }

    /// Shaft power each turbomachine adds to the fluid at the iterate \[W\]
    /// (negative for a turbine), with a flag for the real-fluid machines whose
    /// isentrope could not be differentiated (their energy entries are
    /// FD-patched on the dual path).  The real-fluid isentrope is
    /// differentiated exactly (`real_isentropic_dh_with_partials`).
    fn turbomachine_work<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        x: &[S],
    ) -> SolverResult<Vec<(S, bool)>> {
        let ctx = io.ctx;
        let mut out = Vec::with_capacity(ctx.turbomachines.len());
        for &j in &ctx.turbomachines {
            let b = &ctx.branches[j];
            let up = b.from_idx;
            // A mixture inlet's isentrope is at the iterate's composition.
            let fluid = &*self.fluid_at_iterate(io, mode, up)?;
            let mixture_y = Self::iterate_y_values(io, mode, up);
            // The constant-γ and thermally perfect isentropes are closed
            // form in the evaluation scalar; only a real fluid's goes
            // through the memoized (p, s) flash.
            let real = ideal_gas(fluid).is_none() && thermally_perfect(fluid).is_none();
            let p_in = self.pressure_at(io, up, x);
            let h_in = self.node_h_from_x(io, up, x)?;
            let p_out = self.pressure_at(io, b.to_idx, x);
            let mdot = x[ctx.n_int + j];
            // `work_into_fluid` reads the isentrope only for forward flow
            // through a compressor, or a turbine with a pressure drop.
            let needs_dh = mdot.value() > 0.0
                && match b.closure {
                    MomentumClosure::Compressor => true,
                    MomentumClosure::Turbine => p_in.value() > p_out.value(),
                    _ => false,
                };
            let mut dh_real = None;
            if real && needs_dh {
                let mut inputs = vec![p_in.value(), h_in.value(), p_out.value()];
                if let Some(y) = &mixture_y {
                    inputs.extend_from_slice(y);
                }
                let mut memo = self.work_memo.borrow_mut();
                if S::HAS_DERIVATIVE {
                    match memo.value_with_partials(j, &inputs, || {
                        real_isentropic_dh_with_partials(fluid, inputs[0], inputs[1], inputs[2])
                    }) {
                        Ok((v, d)) => {
                            let mut dh = lift(v, d, [p_in, h_in, p_out]);
                            if let Some(y) = &mixture_y {
                                match Self::isentrope_composition_partials(io, up, y, &inputs, v) {
                                    Ok(g) => {
                                        let ys =
                                            mode.mixture_y(up).ok_or(SolverError::Invariant(
                                                "mixture node without a composition",
                                            ))?;
                                        for (k, gk) in g.iter().enumerate() {
                                            dh += (ys[k] - S::constant(ys[k].value())) * *gk;
                                        }
                                    }
                                    Err(_) => {
                                        out.push((S::constant(0.0), true));
                                        continue;
                                    }
                                }
                            }
                            dh_real = Some(dh);
                        }
                        Err(_) => {
                            out.push((S::constant(0.0), true));
                            continue;
                        }
                    }
                } else {
                    dh_real = Some(S::constant(memo.value(j, &inputs, || {
                        real_isentropic_dh(fluid, inputs[0], inputs[1], inputs[2])
                    })?));
                }
            }
            let t_in = mode.ph(io, up, p_in, h_in)?.t;
            let cp = if ideal_gas(fluid).is_some() {
                mode.cp(io, up, p_in, h_in)?
            } else {
                S::constant(0.0)
            };
            let m = MachineIn {
                mdot,
                p_in,
                t_in,
                h_in: h_in.value(),
                cp,
                p_out,
                dh_real,
            };
            out.push((work_into_fluid(b, fluid, &m)?, false));
        }
        Ok(out)
    }

    /// Power each pump of [`SolverContext::pumps`] adds to the energy of
    /// its fluid at the iterate \[W\], with the node it discharges into
    /// (the to node for ṁ ≥ 0, the from node under reverse flow), in the
    /// evaluation scalar (exact partials in ṁ and the P and h of the node the
    /// flow leaves).  The density is that node's, as in the momentum row and
    /// the shaft torque.  At ṁ = 0 the power is 0 on either side, so the
    /// switch of nodes there is continuous in value, as the upwinding is.
    fn pump_work<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        x: &[S],
    ) -> SolverResult<Vec<(usize, S)>> {
        let ctx = io.ctx;
        let mut out = Vec::with_capacity(ctx.pumps.len());
        for &j in &ctx.pumps {
            let b = &ctx.branches[j];
            let mdot = x[ctx.n_int + j];
            let (up, down) = if mdot.value() >= 0.0 {
                (b.from_idx, b.to_idx)
            } else {
                (b.to_idx, b.from_idx)
            };
            let p_up = self.pressure_at(io, up, x);
            let rho = if self.use_ph[up] {
                let h_up = self.node_h_from_x(io, up, x)?;
                mode.ph(io, up, p_up, h_up)?.rho
            } else {
                mode.rho_pt(io, up, p_up, io.state.node_t[up])?
            };
            out.push((
                down,
                pump_power_into_fluid(b, &*ctx.node_fluid[up], mdot, rho)?,
            ));
        }
        Ok(out)
    }

    /// Add the pump work delivered into internal node `i` (the node each
    /// pump discharges into).
    fn add_pump_work<S: DropScalar>(
        &self,
        io: &KernelIo<'_>,
        i: usize,
        work: &[(usize, S)],
        mut h_sum: S,
    ) -> S {
        let node = io.ctx.internal_nodes[i];
        for &(down, w) in work {
            if down == node {
                h_sum += w;
            }
        }
        h_sum
    }

    /// Add the turbomachine work delivered into internal node `i` (the
    /// outlet node of the machine, flow forward).
    #[allow(clippy::too_many_arguments)]
    fn add_turbomachine_work<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        i: usize,
        energy_idx: usize,
        work: &[(S, bool)],
        mut h_sum: S,
        sc: &mut FaceScratch<S>,
    ) -> S {
        let ctx = io.ctx;
        let node = ctx.internal_nodes[i];
        for (k, &j) in ctx.turbomachines.iter().enumerate() {
            let b = &ctx.branches[j];
            if b.to_idx != node {
                continue;
            }
            let (w, fd) = work[k];
            if fd {
                sc.cols.clear();
                sc.cols.push(ctx.n_int + j);
                self.dof.cols_for_node(b.from_idx, true, &mut sc.cols);
                self.dof.cols_for_node(b.to_idx, true, &mut sc.cols);
                mode.mark_fd(energy_idx, &sc.cols);
            } else {
                h_sum += w;
            }
        }
        h_sum
    }

    /// Regulator momentum row.
    #[allow(clippy::too_many_arguments)]
    fn regulator_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        up: &UpstreamState<S>,
        p_from: S,
        p_to: S,
        x: &[S],
        r: &mut [S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let b = &ctx.branches[j];
        let row = ctx.n_int + j;
        let mdot = x[row];
        let UpstreamState { up_p, rho, .. } = *up;
        if S::HAS_DERIVATIVE {
            sc.cols.clear();
            sc.cols.push(row);
            self.dof
                .cols_for_node(b.from_idx, self.use_ph[b.from_idx], &mut sc.cols);
            self.dof
                .cols_for_node(b.to_idx, self.use_ph[b.to_idx], &mut sc.cols);
            mode.mark_fd(row, &sc.cols);
            r[row] = S::constant(0.0);
        } else {
            let down_p = if mdot.value() >= 0.0 { p_to } else { p_from };
            let reg = b.regulator()?;
            r[row] =
                S::constant(reg.residual(mdot.value(), rho.value(), up_p.value(), down_p.value()));
        }
        Ok(())
    }

    /// The generic momentum row: P_from − P_to − ΔP(ṁ) − accel − inertia, with
    /// the component's pressure drop ΔP, the momentum-flux (acceleration) term
    /// and, for pipes with inertia, the transient ΔP = (L/A)·dṁ/dt.
    #[allow(clippy::too_many_arguments)]
    fn pressure_balance_row<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        up: &UpstreamState<S>,
        p_from: S,
        p_to: S,
        x: &[S],
        sc: &FaceScratch<S>,
    ) -> SolverResult<S> {
        let ctx = io.ctx;
        let n_int = ctx.n_int;
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        let comp = b.component.as_ref();
        let dt = self.dt;
        let transient = self.is_transient(io);
        let UpstreamState {
            up_node,
            rho,
            mu,
            up_t,
            ..
        } = *up;
        // A component that reads the fluid (a user component's `args.fluid`)
        // sees a mixture at the upstream composition of the iterate.
        let up_fluid = if ctx.node_mixture[up_node].is_some() {
            Some(self.fluid_at_iterate(io, mode, up_node)?)
        } else {
            None
        };
        let drop_ctx = DropContext {
            t: self.t,
            temperature: Some(up_t),
            fluid: Some(up_fluid.as_ref().unwrap_or(&ctx.branch_fluid[j])),
            p_from: Some(p_from.value()),
            p_to: Some(p_to.value()),
        };

        let dp = component_pressure_drop(mdot, rho, mu, comp, &drop_ctx)?;

        let mut inertia_term = S::constant(0.0);
        if let (true, Some(dt), Some(prev), Some((l, a))) =
            (transient, dt, io.prev_state, b.pipe_inertia)
        {
            let mdot_prev = prev.mdots[j];
            inertia_term = if S::HAS_DERIVATIVE {
                ((mdot - mdot_prev) / dt) * (l / a)
            } else {
                ((mdot - mdot_prev) * (l / a)) / dt
            };
        }

        // Momentum flux (settings.momentumFlux, momentumFluxScheme):
        //   "upwind" (default) — donor-cell momentum advection,
        //     ΔP_accel = (ṁ_j·u_j − ṁ_j·ū_up)/Ā with u_j at the branch's
        //     own DONOR density, ū_up the mass-flow-weighted velocity of
        //     the branches feeding the donor node;
        //   "central" — legacy exact integral form (ṁ/Ā)(u_to − u_from)
        //     at the ENDPOINT states.
        let mut accel_term = S::constant(0.0);
        let accel_area = if ctx.momentum_flux && !self.junction_inlet[j] {
            comp.area()
        } else {
            None
        };
        if let Some(accel_area) = accel_area
            && accel_area > 0.0
        {
            let area_to = comp.area_out();
            let a_out = area_to.unwrap_or(accel_area);
            if self.upwind_flux && !sc.feeders[j].is_empty() {
                let u_own = sc.u_face[j];
                let mut sum_m = S::constant(0.0);
                let mut sum_mu = S::constant(0.0);
                for &i in &sc.feeders[j] {
                    let am = sign_abs(x[n_int + i]);
                    sum_m += am;
                    sum_mu += am * sc.u_face[i];
                }
                let u_up = sum_mu / sum_m;
                let area_mean = if a_out != accel_area {
                    0.5 * (accel_area + a_out)
                } else {
                    accel_area
                };
                accel_term = (mdot * (u_own - u_up)) / area_mean;
            } else {
                // Central scheme, or no upstream areal branch — the
                // central endpoint form is exact for the within-branch
                // acceleration.
                let rho_from = match self.drawn_outflow(io, mode, j, b.from_idx, x)? {
                    Some(d) => d.rho,
                    None => self.rho_at_node(io, mode, b.from_idx, p_from, accel_area, mdot, x)?,
                };
                let rho_to = match self.drawn_outflow(io, mode, j, b.to_idx, x)? {
                    Some(d) => d.rho,
                    None => self.rho_at_node(io, mode, b.to_idx, p_to, a_out, mdot, x)?,
                };
                accel_term = match area_to {
                    Some(at) if at != accel_area => {
                        let area_mean = 0.5 * (accel_area + at);
                        (mdot / area_mean) * (mdot / (rho_to * at) - mdot / (rho_from * accel_area))
                    }
                    // Constant-area branch — legacy expression.
                    _ => {
                        ((mdot * mdot) / (accel_area * accel_area))
                            * (rho_to.recip() - rho_from.recip())
                    }
                };
            }
        }
        Ok(p_from - p_to - dp - accel_term - inertia_term)
    }

    /// Energy rows of an h-primary system (extended real-fluid transient and
    /// coupled h-system), one per node with an h column.  With
    /// settings.kineticEnergy the fluxed quantity is the stagnation enthalpy
    /// h₀ = h + v²/2, v = ṁ/(ρA) at the branch endpoint on the upwind node's
    /// side.
    fn energy_rows<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        x: &[S],
        mode: &mut M,
        r: &mut [S],
        sc: &mut FaceScratch<S>,
        tanks: &[TankExchange<S>],
    ) -> SolverResult<()> {
        if !self.h_primary {
            return Ok(());
        }
        let ctx = io.ctx;
        let state = io.state;
        let n_int = ctx.n_int;
        let hx_q = self.heat_exchanger_duties(io, mode, x)?;
        let turbo_w = if ctx.turbomachines.is_empty() {
            Vec::new()
        } else {
            self.turbomachine_work(io, mode, x)?
        };
        let pump_w = if ctx.pumps.is_empty() {
            Vec::new()
        } else {
            self.pump_work(io, mode, x)?
        };
        let wall_t = self.wall_temperatures(io, mode, x)?;
        for i in 0..n_int {
            let node = ctx.internal_nodes[i];
            let Some(energy_idx) = self.energy_col_h(node) else {
                continue;
            };
            let p_curr = x[i];
            let h_curr = x[energy_idx];

            // Reacting junction: the node's energy row IS the
            // thermochemical closure.  Normalisation is FROZEN at the
            // outer state, never a function of x.  On the dual path the
            // whole row is FD-patched (the CEA table is only C0 at grid
            // lines and clamped at its edges).
            if let Some(jk) = self.junction_of_node[node] {
                let jn = &ctx.junctions[jk];
                if S::HAS_DERIVATIVE {
                    sc.cols.clear();
                    sc.cols.push(energy_idx);
                    sc.cols.push(i);
                    for idxs in jn.role_branches.values() {
                        for &idx in idxs {
                            sc.cols.push(n_int + idx);
                        }
                    }
                    mode.mark_fd(energy_idx, &sc.cols);
                    r[energy_idx] = S::constant(0.0);
                } else {
                    let mut by_role = indexmap::IndexMap::new();
                    for (role, idxs) in &jn.role_branches {
                        let mut sum = 0.0;
                        for &idx in idxs {
                            sum += x[n_int + idx].value().abs();
                        }
                        by_role.insert(role.clone(), sum);
                    }
                    let (model, efficiency) = jn
                        .thermochemistry()
                        .expect("junction_of_node holds thermochemistry junctions");
                    let t0 = model.evaluate(p_curr.value(), &by_role)?.gas.t0;
                    let h_target =
                        ctx.node_fluid[node].enthalpy_pt(p_curr.value(), efficiency * t0)?;
                    let h_ref = js_max(state.h(node).unwrap_or(h_target).abs(), 1e4);
                    r[energy_idx] = S::constant((h_curr.value() - h_target) / h_ref);
                }
                continue;
            }

            let ph_curr = mode.ph(io, node, p_curr, h_curr)?;
            let t_curr = ph_curr.t;
            let rho_curr = ph_curr.rho;

            let EnergyFlows {
                mut h_sum,
                sum_out,
                ke_out,
                mut has_energy_coupling,
            } = self.node_energy_flows(io, mode, node, rho_curr, x)?;
            if let Some(fuel) = ctx.fuel_source_of_node(node) {
                h_sum += S::constant(fuel.enthalpy_rate());
            }
            if let Some((k, sign)) = self.tank_zone[node] {
                let (_, energy) = Self::zone_terms(&tanks[k], sign);
                h_sum += energy;
                has_energy_coupling = true;
            }
            h_sum = self.add_branch_heat(io, mode, i, energy_idx, h_sum, x, sc)?;
            h_sum = self.add_exchanger_duty(io, mode, i, energy_idx, &hx_q, h_sum, x, sc);
            if !turbo_w.is_empty() {
                h_sum = self.add_turbomachine_work(io, mode, i, energy_idx, &turbo_w, h_sum, sc);
            }
            if !pump_w.is_empty() {
                h_sum = self.add_pump_work(io, i, &pump_w, h_sum);
            }
            let (q_conv, convects) =
                self.convection_heat_rate(io, mode, node, t_curr, x, &wall_t)?;
            has_energy_coupling |= convects;
            let q = ctx.heat_input_of_node(node);

            r[energy_idx] = self.energy_residual(
                io,
                mode,
                i,
                x,
                EnergyBalance {
                    p_curr,
                    h_curr,
                    rho_curr,
                    h_sum,
                    sum_out,
                    ke_out,
                    q,
                    q_conv,
                    has_energy_coupling,
                },
            )?;
        }
        Ok(())
    }

    /// Enthalpy flow into the node (upwinded on ṁ), the outflow and its
    /// kinetic energy; see `energy_rows`.
    fn node_energy_flows<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        node: usize,
        rho_curr: S,
        x: &[S],
    ) -> SolverResult<EnergyFlows<S>> {
        let ctx = io.ctx;
        let n_int = ctx.n_int;
        let mut h_sum = S::constant(0.0);
        let mut sum_out = S::constant(0.0);
        let mut ke_out = S::constant(0.0);
        let mut has_energy_coupling = false;
        for &j in &ctx.incident_branches[node] {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            // A drawing end carries its saturated phase out of the node it
            // leaves and into the node it enters: the same h on both sides.
            if b.to_idx == node && mdot.value() > 0.0 {
                if let Some(d) = self.drawn_state(io, mode, j, b.from_idx, true, x)? {
                    let ke = self.half_v2(io, j, BranchEnd::From, mdot, d.rho);
                    h_sum += mdot * (d.h + ke);
                } else {
                    let h_up = self.node_h_from_x(io, b.from_idx, x)?;
                    let ke =
                        self.ke_inflow(io, mode, b.from_idx, j, BranchEnd::From, mdot, h_up, x)?;
                    h_sum += mdot * (h_up + ke);
                }
            } else if b.from_idx == node && mdot.value() < 0.0 {
                if let Some(d) = self.drawn_state(io, mode, j, b.to_idx, false, x)? {
                    let ke = self.half_v2(io, j, BranchEnd::To, mdot, d.rho);
                    h_sum += -mdot * (d.h + ke);
                } else {
                    let h_up = self.node_h_from_x(io, b.to_idx, x)?;
                    let ke = self.ke_inflow(io, mode, b.to_idx, j, BranchEnd::To, mdot, h_up, x)?;
                    h_sum += -mdot * (h_up + ke);
                }
            } else if b.from_idx == node && mdot.value() > 0.0 {
                if let Some(d) = self.drawn_state(io, mode, j, node, true, x)? {
                    let ke = self.half_v2(io, j, BranchEnd::From, mdot, d.rho);
                    h_sum -= mdot * (d.h + ke);
                } else {
                    sum_out += mdot;
                    ke_out += mdot * self.half_v2(io, j, BranchEnd::From, mdot, rho_curr);
                }
                has_energy_coupling = true;
            } else if b.to_idx == node && mdot.value() < 0.0 {
                if let Some(d) = self.drawn_state(io, mode, j, node, false, x)? {
                    let ke = self.half_v2(io, j, BranchEnd::To, mdot, d.rho);
                    h_sum -= -mdot * (d.h + ke);
                } else {
                    sum_out += -mdot;
                    ke_out += -mdot * self.half_v2(io, j, BranchEnd::To, mdot, rho_curr);
                }
                has_energy_coupling = true;
            }
        }
        Ok(EnergyFlows {
            h_sum,
            sum_out,
            ke_out,
            has_energy_coupling,
        })
    }

    /// Add the HeatedPipe branch heat delivered into internal node `i` to
    /// `h_sum` and return the new sum.  Not dual-computable: the value on the
    /// scalar path, FD-patched columns on the dual path.
    #[allow(clippy::too_many_arguments)]
    fn add_branch_heat<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        i: usize,
        energy_idx: usize,
        mut h_sum: S,
        x: &[S],
        sc: &mut FaceScratch<S>,
    ) -> SolverResult<S> {
        let ctx = io.ctx;
        let n_int = ctx.n_int;
        let node = ctx.internal_nodes[i];
        // HeatedPipe branch heat (not dual-computable: value on the
        // scalar path, FD-patched columns on the dual path).
        for &j in &self.branch_heat_incident[i] {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            let dn_node = if mdot.value() >= 0.0 {
                b.to_idx
            } else {
                b.from_idx
            };
            if dn_node != node {
                continue;
            }
            let up = if mdot.value() >= 0.0 {
                b.from_idx
            } else {
                b.to_idx
            };
            if S::HAS_DERIVATIVE {
                sc.cols.clear();
                sc.cols.push(n_int + j);
                self.dof.cols_for_node(up, true, &mut sc.cols);
                mode.mark_fd(energy_idx, &sc.cols);
            } else {
                let p_up = self.pressure_at(io, up, x).value();
                let h_up = self.node_h_from_x(io, up, x)?.value();
                let fluid = self.fluid_at_iterate(io, mode, up)?;
                let ph_up = safe_state_ph(&*fluid, p_up, h_up)?;
                let branch_fluid = if ctx.node_mixture[up].is_some() {
                    &fluid
                } else {
                    &ctx.branch_fluid[j]
                };
                let heat = b.component.branch_heat(
                    mdot.value(),
                    ph_up.t,
                    ph_up.cp.unwrap_or(0.0),
                    Some(branch_fluid),
                    Some(p_up),
                    Some(h_up),
                )?;
                h_sum += heat;
            }
        }
        Ok(h_sum)
    }

    /// Duty into "this" stream of every heat exchanger at the iterate \[W\],
    /// differentiable on the dual path (lumped ε-NTU through the generic
    /// closure, segmented mode through the implicit function theorem).
    fn heat_exchanger_duties<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        x: &[S],
    ) -> SolverResult<Vec<S>> {
        let ctx = io.ctx;
        let mut out = Vec::with_capacity(ctx.heat_exchangers.len());
        for (k, hx) in ctx.heat_exchangers.iter().enumerate() {
            let (this, up_this, rev_this) = self.stream_inlet(io, mode, hx.branch, x)?;
            let (other, up_other, rev_other) = self.stream_inlet(io, mode, hx.other, x)?;
            // A mixture stream's zone temperatures (segmented mode) are read
            // at the iterate's composition.
            let fluid_this = self.fluid_at_iterate(io, mode, up_this)?;
            let fluid_other = self.fluid_at_iterate(io, mode, up_other)?;
            let duty = ctx.heat_exchanger(k).duty(
                rev_this != rev_other,
                &this,
                &other,
                &*fluid_this,
                &*fluid_other,
            )?;
            out.push(duty.q);
        }
        Ok(out)
    }

    /// The inlet state of branch `j`'s stream (upstream by the sign of ṁ),
    /// its upstream node and whether the flow runs to → from.
    fn stream_inlet<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        j: usize,
        x: &[S],
    ) -> SolverResult<(StreamInlet<S>, usize, bool)> {
        let b = &io.ctx.branches[j];
        let mdot = x[io.ctx.n_int + j];
        let reversed = mdot.value() < 0.0;
        let up = if reversed { b.to_idx } else { b.from_idx };
        let p = self.pressure_at(io, up, x);
        let h = self.node_h_from_x(io, up, x)?;
        let t = mode.ph(io, up, p, h)?.t;
        let cp = mode.cp(io, up, p, h)?;
        Ok((
            StreamInlet {
                p,
                h,
                t,
                cp,
                mdot: sign_abs(mdot),
            },
            up,
            reversed,
        ))
    }

    /// Add the heat-exchanger duties delivered into internal node `i`: `+Q`
    /// at the outlet of "this" stream, `−Q` at the outlet of the other.
    ///
    /// A duty with a mixture stream inlet carries no c_p derivative (the
    /// mixture's c_p is frozen on the dual path) and, segmented, no
    /// composition derivative of its zone temperatures; on the dual path its
    /// entries in the energy row `energy_idx` are FD-patched over both
    /// streams' flows and inlet-node columns.
    #[allow(clippy::too_many_arguments)]
    fn add_exchanger_duty<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        i: usize,
        energy_idx: usize,
        hx_q: &[S],
        mut h_sum: S,
        x: &[S],
        sc: &mut FaceScratch<S>,
    ) -> S {
        let ctx = io.ctx;
        let node = ctx.internal_nodes[i];
        let upstream = |j: usize| {
            let b = &ctx.branches[j];
            if x[ctx.n_int + j].value() >= 0.0 {
                b.from_idx
            } else {
                b.to_idx
            }
        };
        for &(k, this) in &self.hx_incident[i] {
            let hx = &ctx.heat_exchangers[k];
            let j = if this { hx.branch } else { hx.other };
            let b = &ctx.branches[j];
            let dn = if x[ctx.n_int + j].value() >= 0.0 {
                b.to_idx
            } else {
                b.from_idx
            };
            if dn != node {
                continue;
            }
            if this {
                h_sum += hx_q[k];
            } else {
                h_sum -= hx_q[k];
            }
            if S::HAS_DERIVATIVE {
                let (up_a, up_b) = (upstream(hx.branch), upstream(hx.other));
                if ctx.node_mixture[up_a].is_some() || ctx.node_mixture[up_b].is_some() {
                    sc.cols.clear();
                    sc.cols.push(ctx.n_int + hx.branch);
                    sc.cols.push(ctx.n_int + hx.other);
                    self.dof.cols_for_node(up_a, true, &mut sc.cols);
                    self.dof.cols_for_node(up_b, true, &mut sc.cols);
                    mode.mark_fd(energy_idx, &sc.cols);
                }
            }
        }
        h_sum
    }

    /// Solid-unknown temperatures at the iterate through the wall response,
    /// by thermal unknown; empty without one.
    fn wall_temperatures<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        x: &[S],
    ) -> SolverResult<Vec<S>> {
        let Some(resp) = &self.wall_response else {
            return Ok(Vec::new());
        };
        let mut t_f = Vec::with_capacity(resp.fluid_nodes().len());
        for &o in resp.fluid_nodes() {
            let p_o = self.pressure_at(io, o, x);
            let h_o = self.node_h_from_x(io, o, x)?;
            t_f.push(mode.ph(io, o, p_o, h_o)?.t);
        }
        Ok((0..io.ctx.n_solid)
            .map(|i| resp.temperature(i, &t_f))
            .collect())
    }

    /// Convection heat rate into the node, Σ h_eff·A·(T_other − T_node) \[W\];
    /// the flag is true when any convection conductor touches the node.  A
    /// solid unknown is read from `wall_t` (see [`WallResponse`]) when the
    /// node is one the response depends on.
    #[allow(clippy::too_many_arguments)]
    fn convection_heat_rate<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        node: usize,
        t_curr: S,
        x: &[S],
        wall_t: &[S],
    ) -> SolverResult<(S, bool)> {
        let ctx = io.ctx;
        let state = io.state;
        let n = &ctx.nodes[node];
        let mut has_energy_coupling = false;
        // Convection heat rate (h frozen within a Jacobian build).
        let mut q_conv = S::constant(0.0);
        for &k in &ctx.convection_conductors[node] {
            let cond = &ctx.conductors[k];
            let ConductorKind::Convection { area, .. } = cond.kind else {
                continue;
            };
            let other = if cond.from == n.id {
                cond.to_ref
            } else {
                cond.from_ref
            };
            let h_eff = effective_h(ctx, Some(&self.conductor_h_map), k);
            let g = h_eff * area;
            let t_other = match other {
                super::types::TempRef::Fluid(o) if ctx.nodes[o].internal.is_some() => {
                    let p_o = self.pressure_at(io, o, x);
                    let h_o = self.node_h_from_x(io, o, x)?;
                    mode.ph(io, o, p_o, h_o)?.t
                }
                super::types::TempRef::Solid(k)
                    if !wall_t.is_empty()
                        && self
                            .wall_response
                            .as_ref()
                            .is_some_and(|r| r.slot(node).is_some()) =>
                {
                    match ctx.solid_index[k] {
                        Some(si) => wall_t[si],
                        None => S::constant(other.temperature(state)),
                    }
                }
                other => S::constant(other.temperature(state)),
            };
            q_conv += (t_other - t_curr) * g;
            has_energy_coupling = true;
        }
        Ok((q_conv, has_energy_coupling))
    }

    /// The energy residual of internal node `i` from its balance terms:
    /// transient — sources minus the storage rate (raw Watts, so the
    /// h-equation has a natural scale); steady — the net balance (made
    /// dimensionless in the coupled h-system).
    fn energy_residual<S: DropScalar, M: Mode<S>>(
        &mut self,
        io: &KernelIo<'_>,
        mode: &mut M,
        i: usize,
        x: &[S],
        e: EnergyBalance<S>,
    ) -> SolverResult<S> {
        let ctx = io.ctx;
        let node = ctx.internal_nodes[i];
        let n = &ctx.nodes[node];
        let dt = self.dt;
        let transient = self.is_transient(io);
        let EnergyBalance {
            p_curr,
            h_curr,
            rho_curr,
            h_sum,
            sum_out,
            ke_out,
            q,
            q_conv,
            has_energy_coupling,
        } = e;
        let r_energy;
        if let (true, Some(dt), Some(prev), Some(law)) =
            (transient, dt, io.prev_state, &ctx.volume_laws[node])
        {
            // Variable volume: storage at V(P, x) and the boundary work
            // P·(V − V_prev)/dt done by the fluid on the moving wall.
            let positions = positions_in(x, ctx.interfaces.len());
            let v = law.volume(p_curr, positions);
            let v_prev = law.volume_of_state(prev, node);
            let m_curr = rho_curr * v;
            let m_prev = prev.node_rho[node] * v_prev;
            let u_prev = self.u_prev(io, i)?;
            let u_curr = mode.u_curr(io, node, p_curr, h_curr, rho_curr)?;
            let mut sources = h_sum - sum_out * h_curr - ke_out + q + q_conv;
            if law.boundary_work {
                sources -= p_curr * (v - v_prev) / dt;
            }
            r_energy = sources - (m_curr * u_curr - m_prev * u_prev) / dt;
        } else if let (true, Some(dt), Some(prev)) = (transient, dt, io.prev_state) {
            let v_total = n.volume;
            let mut v = v_total;
            let mut v_prev = v_total;
            if let Some((vg0, poly)) = n.gas_cushion {
                let p0 = n.pressure.unwrap_or(p_curr.value());
                let c = p0 * crate::js_compat::js_pow(vg0, poly);
                let vg_curr = crate::js_compat::js_pow(c / p_curr.value(), 1.0 / poly);
                let p_prev = prev.node_p[node];
                let vg_prev = crate::js_compat::js_pow(c / p_prev, 1.0 / poly);
                v = v_total - vg_curr;
                v_prev = v_total - vg_prev;
            }
            let m_curr = rho_curr * v;
            let rho_prev = prev.node_rho[node];
            let m_prev = rho_prev * v_prev;
            let u_prev = self.u_prev(io, i)?;
            let u_curr = mode.u_curr(io, node, p_curr, h_curr, rho_curr)?;
            // Extended system: raw Watts so the h-equation has a
            // natural scale.
            let sources = h_sum - sum_out * h_curr - ke_out + q + q_conv;
            r_energy = sources - (m_curr * u_curr - m_prev * u_prev) / dt;
        } else {
            let bal = h_sum - sum_out * h_curr - ke_out + q + q_conv;
            if self.use_coupled_h {
                // Dimensionless via the fixed per-node throughput
                // reference; degenerate nodes (no outflow, no
                // conductor) pin h to the frozen state so the column
                // is never identically zero.
                if has_energy_coupling {
                    r_energy = bal / self.h_power_ref[i];
                } else {
                    let h_pin = self.frozen_h(io, node)?;
                    r_energy = (h_curr - h_pin) / js_max(h_pin.abs(), 1e4);
                }
            } else {
                r_energy = bal;
            }
        }
        Ok(r_energy)
    }

    /// v²/2 carried by branch j at the given endpoint and density; 0 when
    /// kineticEnergy is off or the component has no flow area.
    fn half_v2<S: Scalar>(
        &self,
        io: &KernelIo<'_>,
        j: usize,
        end: BranchEnd,
        mdot: S,
        rho: S,
    ) -> S {
        if !io.ctx.kinetic_energy {
            return S::constant(0.0);
        }
        let comp = io.ctx.branches[j].component.as_ref();
        let Some(a) = kinetic_end_area(comp, end) else {
            return S::constant(0.0);
        };
        if !(a > 0.0) || !(rho.value() > 0.0) {
            return S::constant(0.0);
        }
        let v = mdot / (rho * a);
        if S::HAS_DERIVATIVE {
            (v * v) * 0.5
        } else {
            (v * 0.5) * v
        }
    }

    /// Kinetic term for an INFLOW: density at the upwind node's own (P, h).
    #[allow(clippy::too_many_arguments)]
    fn ke_inflow<S: DropScalar, M: Mode<S>>(
        &self,
        io: &KernelIo<'_>,
        mode: &mut M,
        up: usize,
        j: usize,
        end: BranchEnd,
        mdot: S,
        h_up: S,
        x: &[S],
    ) -> SolverResult<S> {
        if !io.ctx.kinetic_energy {
            return Ok(S::constant(0.0));
        }
        let p_up = self.pressure_at(io, up, x);
        let rho_up = mode.ph(io, up, p_up, h_up)?.rho;
        Ok(self.half_v2(io, j, end, mdot, rho_up))
    }

    // ── Jacobian builders ────────────────────────────────────────────────

    /// Set the smallest finite-difference step of the mass-flow columns
    /// \[kg/s\]; [`MDOT_FD_FLOOR`] until called.
    pub fn set_mdot_fd_floor(&mut self, floor: f64) {
        self.mdot_fd_floor = floor;
    }

    /// The internal mixture node whose P, h or mass-fraction column is `k`.
    fn mixture_column_node(&self, io: &KernelIo<'_>, k: usize) -> Option<usize> {
        let ctx = io.ctx;
        if ctx.mixtures.is_empty() {
            return None;
        }
        let node = match self.dof.kind_of(k) {
            DofKind::P => ctx
                .internal_nodes
                .iter()
                .copied()
                .find(|&n| self.dof.pressure_col(n) == Some(k))?,
            DofKind::H => self.dof.energy_node_of(k)?,
            DofKind::MassFraction => self.dof.y_node_of(k)?.0,
            _ => return None,
        };
        ctx.node_mixture[node].is_some().then_some(node)
    }

    /// The phase of each component of mixture node `node` at the iterate `x`
    /// (`None` for an absent one); `None` when the state cannot be evaluated
    /// (a composition off the simplex, a pressure out of range).
    fn mixture_phases(
        &self,
        io: &KernelIo<'_>,
        node: usize,
        x: &[f64],
    ) -> Option<Vec<Option<FluidPhase>>> {
        let ctx = io.ctx;
        let m = ctx.node_mixture[node]?;
        let p = x[self.dof.pressure_col(node)?];
        let h = self.node_h_from_x(io, node, x).ok()?;
        let (c0, n) = self.dof.y_cols(node)?;
        let y = ctx.mixtures[m].compose(&x[c0..c0 + n]);
        if y.iter().any(|&v| !(v >= 0.0)) {
            return None;
        }
        let st = mixture_ph_state(io, node, m, p, h, &y).ok()?;
        Some(
            st.st
                .components
                .iter()
                .map(|c| c.map(|c| c.phase))
                .collect(),
        )
    }

    /// Step, direction and whether a central difference is allowed for the
    /// finite-difference column `k` of mixture node `node`, from the legacy
    /// step `h` in direction `dir`.
    ///
    /// A condensable component crossing its own saturation boundary (the
    /// dew point at fog onset, the bubble point of a nearly all-liquid
    /// component) puts a kink in ρ, T and u of the node and a jump in its
    /// equilibrium sound speed, hence in a compressible orifice's κ and in
    /// the choice of its flow law.  A difference across it is neither
    /// one-sided derivative: at a He–N₂O state 3e-5 in quality from either
    /// N₂O edge the legacy steps (1 % of h, 1e-4 of P) cross it and miss the
    /// analytic entries by up to 160× (`tests/real_mixture_network.rs`).  The
    /// step therefore keeps every component's phase of the base state: the
    /// central difference when both sides do, else the one side that does
    /// (the pure-fluid two-phase rule above, steps away from the edge), and
    /// the step is cut by 10 until one side does or it reaches
    /// [`MIXTURE_FD_STEP_FLOOR`].  A state too close to the edge for any of
    /// them keeps the legacy step.
    fn mixture_fd_step(
        &self,
        io: &KernelIo<'_>,
        x: &[f64],
        k: usize,
        node: usize,
        h: f64,
        dir: f64,
    ) -> (f64, f64, bool) {
        let Some(base) = self.mixture_phases(io, node, x) else {
            return (h, dir, true);
        };
        let floor = MIXTURE_FD_STEP_FLOOR * js_max(x[k].abs(), 1.0);
        let mut xp = x.to_vec();
        let mut step = h;
        while step >= floor {
            let mut keeps = |d: f64| {
                xp[k] = x[k] + d * step;
                self.mixture_phases(io, node, &xp).as_ref() == Some(&base)
            };
            let (fwd, bwd) = (keeps(dir), keeps(-dir));
            match (fwd, bwd) {
                (true, true) => return (step, dir, true),
                (true, false) => return (step, dir, false),
                (false, true) => return (step, -dir, false),
                (false, false) => step *= 0.1,
            }
        }
        (h, dir, true)
    }

    /// One finite-difference Jacobian column with the legacy step heuristics
    /// (`fdJacobianColumn`).  Leaves the column untouched (zero) when every
    /// perturbation attempt fails.
    pub fn fd_jacobian_column(
        &mut self,
        io: &KernelIo<'_>,
        x: &[f64],
        k: usize,
        r0: &[f64],
        jac: &mut Matrix,
    ) -> SolverResult<()> {
        let ctx = io.ctx;
        let n = x.len();
        let kind = self.dof.kind_of(k);
        let h;
        let mut step_dir = 1.0;
        if kind == DofKind::H {
            // h variables (J/kg): 5 %… of h for single-phase to get a
            // measurable change; keep a small step for two-phase so we do not
            // jump across the dome boundary.
            let h_val = x[k];
            let h_node = self.dof.energy_node_of(k).expect("energy column");
            let p_node = x[self.dof.pressure_col(h_node).expect("internal")];
            // A mixture node has no dome of its own (a fogged component sits
            // inside the single-phase-like mixture state).  It takes the
            // small two-phase step: its flash converges to 1e-13 relative,
            // so 100 J/kg is a measurable change, and the 1 % step's
            // truncation (about 1 % of the entry, ρ ∝ 1/h in a gas) misses
            // the curvature near a component's saturation boundary by more;
            // `mixture_fd_step` keeps the step on one side of that boundary.
            let is_mixture = ctx.node_mixture[h_node].is_some();
            let two_phase = if is_mixture {
                false
            } else {
                // A base state whose properties cannot be evaluated (a node
                // driven to a pressure outside the fluid's range) skips the
                // column like a perturbation that fails below.
                let Ok(ph_check) = safe_state_ph(&*ctx.node_fluid[h_node], p_node, h_val) else {
                    return Ok(());
                };
                matches!(ph_check.quality, Some(q) if q > 0.0 && q < 1.0)
            };
            if two_phase {
                h = js_max(h_val.abs() * 1e-5, 100.0);
                // One-sided step away from the nearest saturation boundary to
                // avoid crossing the dome edge where dρ/dh jumps ~50×.
                let fluid = &ctx.node_fluid[h_node];
                if !fluid.capabilities().saturation {
                    return Err(SolverError::Invariant(
                        "two-phase node without a real fluid",
                    ));
                }
                let Ok(sat) = fluid.saturation(p_node) else {
                    return Ok(());
                };
                let (hf, hg) = (sat.hf, sat.hg);
                let dist_liquid = h_val - hf;
                let dist_vapor = hg - h_val;
                if dist_vapor < h && dist_liquid >= h {
                    step_dir = -1.0;
                } else if dist_liquid < h && dist_vapor >= h {
                    step_dir = 1.0;
                } else if dist_vapor < dist_liquid {
                    step_dir = -1.0;
                }
                if step_dir == 1.0 && h_val + h > hg {
                    step_dir = -1.0;
                }
                if step_dir == -1.0 && h_val - h < hf {
                    step_dir = 1.0;
                }
            } else if is_mixture {
                h = js_max(h_val.abs() * 1e-5, 100.0);
            } else {
                h = js_max(h_val.abs() * 0.01, 1000.0);
            }
        } else if ctx.is_real_fluid && kind == DofKind::P {
            // Pressure variables: for the extended system a larger step so
            // single-phase density changes are measurable; for segregated the
            // small step (two-phase dome crossing is the dominant concern).
            h = if self.use_extended_system {
                js_max(x[k].abs() * 1e-4, 100.0)
            } else {
                js_max(x[k].abs() * 1e-6, 1.0)
            };
        } else if kind == DofKind::Position {
            // Interface displacement: a micro-stroke step.
            h = js_max(x[k].abs(), self.dof.stroke_of(k)) * 1e-7;
        } else if kind == DofKind::Mdot || kind == DofKind::ExchangeFlow {
            h = js_max(x[k].abs() * 1e-6, self.mdot_fd_floor);
        } else if kind == DofKind::MassFraction {
            // The legacy relative step on the column's unit scale.  Raising
            // Y_k lowers the implied Y_N = 1 − ΣY_i by as much, so the step
            // turns toward the interior of the simplex when Y_N cannot give
            // it (the layer refuses a negative fraction).
            h = MASS_FRACTION_FD_STEP;
            let (node, _) = self.dof.y_node_of(k).expect("mass-fraction column");
            let (c0, n) = self.dof.y_cols(node).expect("mixture node");
            let y_last = 1.0 - x[c0..c0 + n].iter().sum::<f64>();
            if y_last < h {
                if x[k] < h {
                    return Ok(());
                }
                step_dir = -1.0;
            }
        } else {
            // legacy variables
            h = js_max(x[k].abs() * 1e-6, 1e-6);
        }
        let (h, step_dir, central_ok) = match self.mixture_column_node(io, k) {
            Some(node) => self.mixture_fd_step(io, x, k, node, h, step_dir),
            None => (h, step_dir, true),
        };
        let mut x_pert = std::mem::take(&mut self.x_pert);
        x_pert.clear();
        x_pert.extend_from_slice(x);
        x_pert[k] = x[k] + h * step_dir;
        let mut r1 = std::mem::take(&mut self.r1);
        let mut shrunk = false;
        let mut ok = self.compute_residual(io, &x_pert, &mut r1).is_ok();
        if !ok {
            // Try a much smaller perturbation (density derivatives can be
            // discontinuous across the saturation boundary).
            let shrink = if kind == DofKind::H || (ctx.is_real_fluid && kind == DofKind::P) {
                0.1
            } else {
                1e-4
            };
            x_pert[k] = x[k] + h * shrink * step_dir;
            shrunk = true;
            ok = self.compute_residual(io, &x_pert, &mut r1).is_ok();
        }
        if !ok {
            // Skip this column; leave zeros (direction is ignored by solver).
            self.x_pert = x_pert;
            self.r1 = r1;
            return Ok(());
        }
        // Central differences for real-fluid pressure columns — but only when
        // the forward evaluation actually sits at +h.
        if ctx.is_real_fluid && k < ctx.n_int && !shrunk && central_ok {
            let mut x_minus = std::mem::take(&mut self.x_minus);
            x_minus.clear();
            x_minus.extend_from_slice(x);
            x_minus[k] -= h;
            let mut r_minus = std::mem::take(&mut self.r_minus);
            let ok_minus = self.compute_residual(io, &x_minus, &mut r_minus).is_ok();
            if ok_minus {
                for i in 0..n {
                    jac[i][k] = (r1[i] - r_minus[i]) / (2.0 * h);
                }
            }
            self.x_minus = x_minus;
            self.r_minus = r_minus;
            if ok_minus {
                self.x_pert = x_pert;
                self.r1 = r1;
                return Ok(());
            }
        }
        let denom = x_pert[k] - x[k];
        for i in 0..n {
            jac[i][k] = (r1[i] - r0[i]) / denom;
        }
        self.x_pert = x_pert;
        self.r1 = r1;
        Ok(())
    }

    /// Finite-difference Jacobian (`numericalJacobian`).  `r0`, when given,
    /// must be the residual at `x`.
    pub fn numerical_jacobian(
        &mut self,
        io: &KernelIo<'_>,
        x: &[f64],
        r0: Option<&[f64]>,
        jac: &mut Matrix,
    ) -> SolverResult<()> {
        let track = perf_enabled();
        if track {
            enter_jacobian(JacobianKind::Fd);
        }
        let res = self.numerical_jacobian_body(io, x, r0, jac);
        if track {
            leave_jacobian();
        }
        res
    }

    fn numerical_jacobian_body(
        &mut self,
        io: &KernelIo<'_>,
        x: &[f64],
        r0_in: Option<&[f64]>,
        jac: &mut Matrix,
    ) -> SolverResult<()> {
        let n = x.len();
        jac.reset(n, n);
        let owned;
        let r0: &[f64] = match r0_in {
            Some(r) => r,
            None => match self.residual(io, x) {
                Ok(r) => {
                    owned = r;
                    &owned
                }
                // If the base residual fails, return a zero Jacobian.
                Err(_) => return Ok(()),
            },
        };
        for k in 0..n {
            self.fd_jacobian_column(io, x, k, r0, jac)?;
        }
        Ok(())
    }

    /// Build the per-Jacobian-build property table for the dual path: one
    /// `safe_state_ph` + one `derivatives_ph` per statePH node (internal AND
    /// boundary).  Any property failure degrades the whole build to FD.
    fn build_dual_prop_cache(
        &self,
        io: &KernelIo<'_>,
        x: &[f64],
    ) -> Option<Vec<Option<DualPropEntry>>> {
        let ctx = io.ctx;
        let mut cache = vec![None; ctx.nodes.len()];
        let ys = if ctx.mixtures.is_empty() {
            Vec::new()
        } else {
            self.mixture_compositions(io, x)
        };
        for (id, slot) in cache.iter_mut().enumerate() {
            // Frozen-T nodes never read the cache.
            if !self.use_ph[id] {
                continue;
            }
            if let Some(m) = ctx.node_mixture[id] {
                let p = match ctx.nodes[id].internal {
                    Some(col) => x[col],
                    None => io.state.node_p[id],
                };
                let h = self.node_h_from_x(io, id, x).ok()?;
                let y = ys[id].as_deref()?;
                let v = mixture_ph_state(io, id, m, p, h, y).ok()?;
                let MixturePhPartials {
                    drho_dp_h,
                    drho_dh_p,
                    dt_dp_h,
                    dt_dh_p,
                    drho_dy,
                    dt_dy,
                } = v.st.ph.clone()?;
                let phase = v.st.phase();
                *slot = Some(DualPropEntry {
                    st: PHState {
                        mu: v.mu,
                        ..v.ph_state()
                    },
                    der: PHDerivatives {
                        drho_dp_h,
                        drho_dh_p,
                        dt_dp_h,
                        dt_dh_p,
                        dcp_dp_h: None,
                        dcp_dh_p: None,
                        phase,
                    },
                    mix: Some(MixtureYPartials { drho_dy, dt_dy }),
                });
                continue;
            }
            let f: &dyn FluidModel = &*ctx.node_fluid[id];
            if !f.capabilities().derivatives_ph {
                return None;
            }
            let p = match ctx.nodes[id].internal {
                Some(col) => x[col],
                None => io.state.node_p[id],
            };
            let h = self.node_h_from_x(io, id, x).ok()?;
            let (cp, ch) = clamp_to_valid_ph_for(f, p, h);
            let st = safe_state_ph(f, cp, ch).ok()?;
            let der = f.derivatives_ph(cp, ch).ok()?;
            *slot = Some(DualPropEntry { st, der, mix: None });
        }
        Some(cache)
    }

    /// Wholesale, configuration-level reasons the dual path cannot run at all
    /// (decided ONCE per kernel).
    fn dual_path_unsupported(&mut self, io: &KernelIo<'_>) -> bool {
        if let Some(v) = self.dual_unsupported {
            return v;
        }
        let ctx = io.ctx;
        let unsupported = (|| {
            if ctx.has_species {
                return true;
            }
            // Gas-cushion nodes evaluate density from (P, T) — a PT flash with
            // no dual counterpart on the statePH path (transient only).
            if self.any_ph
                && self.dt.is_some()
                && ctx
                    .internal_nodes
                    .iter()
                    .any(|&i| ctx.nodes[i].gas_cushion.is_some())
            {
                return true;
            }
            // Every node on the frozen-T path needs the fluid duals.
            for id in 0..ctx.nodes.len() {
                if self.use_ph[id] {
                    continue;
                }
                if !ctx.node_fluid[id].capabilities().dual_pt {
                    return true;
                }
            }
            false
        })();
        self.dual_unsupported = Some(unsupported);
        unsupported
    }

    /// Hybrid Jacobian (`hybridJacobian`): exact dual-number derivatives
    /// everywhere the residual is differentiable, FD only for the (row,
    /// column) entries that touch genuinely non-differentiable pieces.
    pub fn hybrid_jacobian(
        &mut self,
        io: &KernelIo<'_>,
        x: &[f64],
        r0: Option<&[f64]>,
        jac: &mut Matrix,
    ) -> SolverResult<()> {
        let track = perf_enabled();
        if track {
            enter_jacobian(JacobianKind::Hybrid);
        }
        let res = self.hybrid_jacobian_body(io, x, r0, jac);
        if track {
            leave_jacobian();
        }
        res
    }

    fn hybrid_jacobian_body(
        &mut self,
        io: &KernelIo<'_>,
        x: &[f64],
        r0_in: Option<&[f64]>,
        jac: &mut Matrix,
    ) -> SolverResult<()> {
        let n = x.len();
        let mut cache: Vec<Option<DualPropEntry>> = Vec::new();
        if self.any_ph {
            match self.build_dual_prop_cache(io, x) {
                Some(c) => cache = c,
                None => return self.numerical_jacobian(io, x, r0_in, jac),
            }
        }
        if self.dual_path_unsupported(io) {
            return self.numerical_jacobian(io, x, r0_in, jac);
        }
        jac.reset(n, n);

        // One seed vector for the whole build: each pass sets exactly one
        // component's derivative to 1 and clears it once the column has been
        // read out (a degenerate row can BE its seed, so the clear comes
        // AFTER the read-out).
        let mut x_dual = std::mem::take(&mut self.x_dual);
        x_dual.clear();
        x_dual.extend(x.iter().map(|&v| Dual::new(v, 0.0)));
        let mut r_dual = std::mem::take(&mut self.r_dual);
        r_dual.clear();
        r_dual.resize(self.dof.n_var, Dual::new(0.0, 0.0));
        let mut scratch = std::mem::take(&mut self.scratch_dual);
        let mut fd_rows: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        let mut result = Ok(());
        for k in 0..n {
            x_dual[k].d = 1.0;
            let mut mode = DualMode {
                cache: &cache,
                fd_rows: &mut fd_rows,
                // The FD marks depend only on the flow directions (values),
                // identical in every pass.
                collect: k == 0,
                ys: Vec::new(),
            };
            if let Err(e) = self.residual_generic(io, &x_dual, &mut mode, &mut r_dual, &mut scratch)
            {
                result = Err(e);
                x_dual[k].d = 0.0;
                break;
            }
            for i in 0..n {
                jac[i][k] = r_dual[i].d;
            }
            x_dual[k].d = 0.0;
        }
        self.x_dual = x_dual;
        self.r_dual = r_dual;
        self.scratch_dual = scratch;
        result?;

        // Per-column FD patch for the non-differentiable pieces, through the
        // shared `fd_jacobian_column` so patched entries are identical to
        // what the pure-FD builder produces for them.
        if !fd_rows.is_empty() {
            let mut fd_cols: BTreeSet<usize> = BTreeSet::new();
            for cols in fd_rows.values() {
                fd_cols.extend(cols.iter().copied());
            }
            let owned;
            let r0: Option<&[f64]> = match r0_in {
                Some(r) => Some(r),
                None => match self.residual(io, x) {
                    Ok(r) => {
                        owned = r;
                        Some(&owned)
                    }
                    Err(_) => None,
                },
            };
            if let Some(r0) = r0 {
                let mut jfd = Matrix::square(n);
                for &k in &fd_cols {
                    self.fd_jacobian_column(io, x, k, r0, &mut jfd)?;
                    for (&row, cols) in &fd_rows {
                        if cols.contains(&k) {
                            jac[row][k] = jfd[row][k];
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Result of [`probe_jacobians`].
#[derive(Debug, Clone)]
pub struct JacobianProbeResult {
    pub x: Vec<f64>,
    pub hybrid: Matrix,
    pub fd: Matrix,
    /// Base residual at x (`None` if the base residual evaluation failed).
    pub r0: Option<Vec<f64>>,
}

/// Options of [`probe_jacobians`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ProbeOptions<'a> {
    pub dt: Option<f64>,
    pub t: Option<f64>,
    pub prev_state: Option<&'a StepState>,
}

/// Test/diagnostics hook (`probeJacobians`): build the Newton kernel for a
/// (ctx, state) pair and evaluate BOTH Jacobian paths at the same point, for
/// entry-by-entry comparison.  `x` defaults to the state vector assembled from
/// `state`.
pub fn probe_jacobians(
    ctx: &SolverContext,
    state: &StepState,
    options: ProbeOptions<'_>,
    x_override: Option<&[f64]>,
) -> SolverResult<JacobianProbeResult> {
    let use_extended_system = ctx.is_real_fluid && options.dt.is_some();
    let use_coupled_h = use_coupled_h_mode(ctx, options.dt);
    let dof = DofMap::uniform(ctx, use_extended_system, use_coupled_h);
    let io = KernelIo {
        ctx,
        state,
        prev_state: options.prev_state,
    };
    let h_map = compute_conductor_h_map(ctx, state, None, options.t, None)?;
    let mut kernel = NewtonKernel::new(
        &io,
        options.dt,
        options.t,
        use_extended_system,
        use_coupled_h,
        dof,
        h_map,
    )?;
    let x: Vec<f64> = match x_override {
        Some(x) => x.to_vec(),
        None => {
            let dof = &kernel.dof;
            let mut xv = vec![0.0; dof.n_var];
            for &node in &ctx.internal_nodes {
                xv[dof.internal_pressure_col(node)] = state.node_p[node];
            }
            for j in 0..ctx.n_branch {
                xv[dof.mdot_col(j)] = state.mdots[j];
            }
            for &node in &dof.energy_nodes {
                xv[dof.energy_col_of(node)] = if dof.energy_kind(node) == EnergyKind::H {
                    match state.h(node) {
                        Some(h) => h,
                        None => ctx.node_fluid[node]
                            .enthalpy_pt(state.node_p[node], state.node_t[node])?,
                    }
                } else {
                    state.node_t[node]
                };
            }
            for k in 0..dof.n_iface {
                xv[dof.position_col(k)] = state.iface_x[k];
            }
            for (k, flows) in state.tank_flows.iter().enumerate() {
                for (c, v) in dof.tank_flow_cols(k).into_iter().zip(flows) {
                    xv[c] = *v;
                }
                if let Some(c) = dof.surface_col(k) {
                    xv[c] = state.tank_surface_gas_p[k];
                }
            }
            super::mixture::fill_mass_fractions(ctx, state, dof, &mut xv);
            xv
        }
    };
    let r0 = kernel.residual(&io, &x).ok();
    let mut hybrid = Matrix::default();
    kernel.hybrid_jacobian(&io, &x, r0.as_deref(), &mut hybrid)?;
    let mut fd = Matrix::default();
    kernel.numerical_jacobian(&io, &x, r0.as_deref(), &mut fd)?;
    Ok(JacobianProbeResult { x, hybrid, fd, r0 })
}
