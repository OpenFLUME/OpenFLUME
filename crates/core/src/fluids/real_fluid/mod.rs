//! [`RealFluid`]: the EOS-backed fluid model, on top of `openflume-heos`.
//!
//! The adapter is [`EosFluid`], generic over the backend's mutable state
//! ([`EosState`], see [`eos_state`]); [`RealFluid`] is
//! `EosFluid<openflume_heos::HeosState>`.  A backend with the same state API
//! (tabular P–h) is `EosFluid<ItsState>` and shares everything below.
//!
//! Port of `src/core/fluids/realFluid.ts`.  The class there is a thin API over
//! CoolProp (via WASM) with a heap of caches and fallback chains; this module
//! keeps every one of them, with the thread-safety design below.
//!
//! # Thread safety and caching
//!
//! The TypeScript caches are module globals keyed by fluid name and one
//! `AbstractState` per fluid is repositioned for every call.  Here each
//! [`RealFluid`] owns its caches and a `pool` of [`HeosState`]s
//! (`RealFluid: Send + Sync`).  Every cache is a small `Mutex<…>` that is held
//! only for the lookup or the insert, never across a flash, so concurrent
//! callers overlap their EOS work; the state a flash runs on is checked out of
//! the pool for the whole operation, so `get_sat_props` cannot reposition the
//! state `state_ph` is about to read (the TypeScript re-flashes in that case;
//! here the earlier flash is simply still valid and is reused — the EOS is
//! deterministic, so the values are identical).
//!
//! Caches are keyed by the EXACT IEEE doubles (quantized keys can flip the
//! phase branch across tiny finite-difference steps) and bounded
//! ([`PROPERTY_CACHE_CAPACITY`]); an eviction only forces a bit-identical
//! recompute.  Cached values are `Copy`, which replaces the TypeScript
//! `Object.freeze` of shared objects.
//!
//! # Differences from the TypeScript failure handling
//!
//! * The "abort / out of bounds" retries on a fresh `AbstractState` guard a
//!   corrupted WASM heap, which does not exist here.  They are kept as
//!   `RealFluid::flash` and friends (a retry on a replaced pooled state when
//!   an error text matches), so they fire if an EOS error ever carries those
//!   words, but `openflume-heos` never produces them.
//! * CoolProp error TEXT inside messages is `openflume-heos`'s (close to
//!   CoolProp's wording, same words for the cases the code branches on:
//!   "saturation", "two-phase").  Messages built by `realFluid.ts` itself
//!   (`Failed … for … at P=…`, the two-phase guard) are byte-identical.
//! * `PropsSI`-based calls never throw in coolprop-wasm; they return
//!   `Infinity`.  Every such site maps a failed flash to `+∞` and then runs
//!   the same `isFinite` checks, so the messages match ("Invalid temperature
//!   Infinity from enthalpy inverse").
//! * The critical point is infallible in the [`FluidModel`] contract
//!   ([`FluidModel::metadata`]); the TypeScript throws on first use when the
//!   critical point is unusable.  [`RealFluid::new`] performs that check once,
//!   at construction.

mod cache;
pub mod eos_state;
mod jsfmt;
mod pool;
mod probe;

use std::any::Any;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use openflume_heos::{HeosState, InputPair, Param, Phase, TabularState};

use cache::ShardedGenCache;
use cache::key_bits;
pub use cache::{GenCacheMap, LruMap, PROPERTY_CACHE_CAPACITY};
pub use jsfmt::{to_exponential as js_to_exponential, to_fixed as js_to_fixed};
use jsfmt::{to_exponential, to_fixed};
use pool::{PooledState, StatePool, lock};
use probe::HeosProbe;

pub use eos_state::{EosSource, EosState};

use super::clamp::{FluidLimits, PhClamper};
use super::{
    CURATED_REAL_FLUIDS, FLUID_CATALOGUE_COUNT, FluidCapabilities, FluidError, FluidMetadata,
    FluidModel, FluidPhase, FluidResult, PHDerivatives, PHState, PTState, REAL_FLUID_CAPABILITIES,
    ReportingPropertiesPH, ReportingProperty, SatProperty, SatProps, TransportProps,
    canonicalize_fluid_name, fluid_has_conductivity_model, fluid_has_viscosity_model,
};
use crate::js_compat::{js_max, js_number_to_string};
use crate::perf::{
    PhCacheKind, PhKeyKind, PropertyCallKind, PropertyGuard, perf_enabled, record_cache_hit,
    record_ph_key,
};

/// Current sizes of the per-instance caches (`getFluidCacheSizes`).  The
/// TypeScript also lists `stateCache`/`criticalCache`/`fluidLimitsCache`
/// (one entry per fluid, process-wide); per instance they are the idle pooled
/// states and the 0/1 "limits computed" flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FluidCacheSizes {
    pub sat_prop_cache: usize,
    pub sat_deriv_cache: usize,
    pub surface_tension_cache: usize,
    pub state_pool: usize,
    pub fluid_limits_cache: usize,
    pub ph_cache: usize,
}

/// Saturation-curve pressure slopes (`satDerivCache` value).
#[derive(Debug, Clone, Copy, PartialEq)]
struct SatDerivs {
    /// dTsat/dP along the saturation curve [K/Pa].
    dtsat: f64,
    /// dh_f/dP (saturated-liquid enthalpy slope).
    dhf: f64,
    /// dh_g/dP (saturated-vapor enthalpy slope; sign is fluid/pressure
    /// dependent: negative for N2/N2O/H2 here, positive for Water below
    /// ~3 MPa).
    dhg: f64,
    /// dρ_f/dP.
    drhof: f64,
    /// dρ_g/dP.
    drhog: f64,
}

/// FUSED `(P, h)` cache entry: one key serves all three entry points.  Fields
/// fill progressively (`state_ph` populates `st` and `u` together, and — for
/// single-phase / supercritical states — `d` eagerly, since the derivative
/// reads cost <5 % of the flash the state is already positioned by).
/// `derivatives_ph` branch-locks to `st.phase` when present.
#[derive(Debug, Clone, Copy, Default)]
struct PhCacheEntry {
    st: Option<PHState>,
    u: Option<f64>,
    d: Option<PHDerivatives>,
}

/// Result of one uncached `(P, h)` evaluation.
struct ComputedPh {
    st: PHState,
    u: Option<f64>,
    d: Option<PHDerivatives>,
}

/// An EOS-backed fluid model over any [`EosState`] backend.  Every cache,
/// fallback chain and the HEM dome algebra live here, once; the backend only
/// flashes and reads.  [`RealFluid`] is the `openflume-heos` instance.
pub struct EosFluid<S: EosState = HeosState> {
    name: &'static str,
    pool: Arc<StatePool<S>>,
    has_viscosity: bool,
    has_conductivity: bool,
    pc: f64,
    tc: f64,
    clamper: PhClamper,
    limits_computed: OnceLock<()>,
    sat_props: ShardedGenCache<u64, SatProps>,
    sat_derivs: ShardedGenCache<u64, SatDerivs>,
    surface_tension: Mutex<LruMap<u64, f64>>,
    ph: ShardedGenCache<(u64, u64), PhCacheEntry>,
}

/// The EOS fluid backed by `openflume-heos` (CoolProp HEOS compatible).
pub type RealFluid = EosFluid<HeosState>;

/// The EOS fluid backed by `openflume-heos`'s lazily built bicubic `(P, h)`
/// tables (`params.backend = "tabular"`, the default since 0.5.0).  Same
/// adapter, caches and fallback chains as [`RealFluid`]; see
/// `docs/dev/tabular-backend.md` for the tables' accuracy and fallbacks.
pub type TabularRealFluid = EosFluid<TabularState>;

impl<S: EosState> fmt::Debug for EosFluid<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealFluid")
            .field("fluid_name", &self.name)
            .finish_non_exhaustive()
    }
}

// ---- error construction ----------------------------------------------------

/// `new FluidPropertyError(fluidName, operation, P, h, cause)`.
fn property_error(name: &str, operation: &str, p: f64, h: Option<f64>, cause: &str) -> FluidError {
    let ctx = match h {
        Some(h) => format!("P={} Pa, h={} J/kg", to_exponential(p, 3), to_fixed(h, 2)),
        None => format!("P={} Pa", to_exponential(p, 3)),
    };
    FluidError::Property(format!("Failed {operation} for {name} at {ctx}: {cause}"))
}

/// A raw EOS error propagating unchanged (a CoolProp `Error` in TypeScript).
fn raw<E: fmt::Display>(e: E) -> FluidError {
    FluidError::Property(e.to_string())
}

fn two_phase_error(name: &str, p: f64, t: f64, quality: f64) -> FluidError {
    FluidError::Property(format!(
        "Two-phase dome detected for {name} at P={} Pa, T={} K (quality={}). Real-fluid solves are currently restricted to single-phase conditions.",
        to_exponential(p, 3),
        to_fixed(t, 2),
        to_fixed(quality, 3)
    ))
}

/// The error text signals CoolProp's saturation/two-phase rejection of a
/// `(P, T)` flash.
fn is_saturation_message(msg: &str) -> bool {
    msg.contains("Saturation") || msg.contains("saturation") || msg.contains("two-phase")
}

/// The error text signals an unrecoverable EOS failure after which a cached
/// state may be corrupted (WASM `abort()` / out-of-bounds access).
fn is_abort_message(msg: &str) -> bool {
    msg.contains("abort") || msg.contains("Abort") || msg.contains("out of bounds")
}

/// `safeRead`: one finite scalar, `None` when the read fails or is not finite.
fn safe_read<E>(r: Result<f64, E>) -> Option<f64> {
    r.ok().filter(|v| v.is_finite())
}

fn pc_phase(p: Phase) -> Option<FluidPhase> {
    match p {
        Phase::Liquid => Some(FluidPhase::Liquid),
        Phase::Gas | Phase::SupercriticalGas => Some(FluidPhase::Vapor),
        _ => None,
    }
}

impl<S: EosState> EosFluid<S> {
    /// `new RealFluid(fluidName)`: any catalogue name or alias.
    pub fn new(fluid_name: &str) -> FluidResult<Self> {
        let Some(name) = canonicalize_fluid_name(fluid_name) else {
            return Err(FluidError::UnknownFluid {
                name: fluid_name.to_string(),
                count: FLUID_CATALOGUE_COUNT,
                curated: CURATED_REAL_FLUIDS.join(", "),
            });
        };
        let fluid = S::Source::load(name).map_err(|e| {
            FluidError::property(format!("EOS backend cannot load \"{name}\": {e}"))
        })?;
        // The critical point gates every downstream phase-region decision
        // (supercritical-vs-subcritical routing in state_ph/derivatives_ph),
        // so a failed or nonsensical lookup fails loudly rather than
        // yielding a made-up value (`getCritical`).
        let (pc, tc) = (fluid.p_critical(), fluid.t_critical());
        if !pc.is_finite() || pc <= 0.0 || !tc.is_finite() || tc <= 0.0 {
            return Err(property_error(
                name,
                "critical-point lookup",
                pc,
                None,
                &format!(
                    "Invalid critical point Pc={} Pa, Tc={} K",
                    js_number_to_string(pc),
                    js_number_to_string(tc)
                ),
            ));
        }
        let pool = Arc::new(StatePool::new(fluid));
        let clamper = PhClamper::new(Arc::new(HeosProbe::new(pool.clone())));
        Ok(Self {
            name,
            pool,
            has_viscosity: fluid_has_viscosity_model(name),
            has_conductivity: fluid_has_conductivity_model(name),
            pc,
            tc,
            clamper,
            limits_computed: OnceLock::new(),
            sat_props: ShardedGenCache::new(PROPERTY_CACHE_CAPACITY),
            sat_derivs: ShardedGenCache::new(PROPERTY_CACHE_CAPACITY),
            surface_tension: Mutex::new(LruMap::new(PROPERTY_CACHE_CAPACITY)),
            ph: ShardedGenCache::new(PROPERTY_CACHE_CAPACITY),
        })
    }

    /// Canonical fluid name (`fluidName`).
    pub fn name(&self) -> &str {
        self.name
    }

    /// Diagnostic cache sizes (`getFluidCacheSizes`), read-only.
    pub fn cache_sizes(&self) -> FluidCacheSizes {
        FluidCacheSizes {
            sat_prop_cache: self.sat_props.len(),
            sat_deriv_cache: self.sat_derivs.len(),
            surface_tension_cache: lock(&self.surface_tension).len(),
            state_pool: self.pool.idle(),
            fluid_limits_cache: usize::from(self.limits_computed.get().is_some()),
            ph_cache: self.ph.len(),
        }
    }

    // ---- EOS access helpers -------------------------------------------------

    /// `updateWithFallback` / the corruption retry shared by every flash site:
    /// an abort-class failure replaces the (possibly poisoned) state with a
    /// fresh one and flashes once more.
    fn flash(
        &self,
        st: &mut PooledState<'_, S>,
        pair: InputPair,
        v1: f64,
        v2: f64,
    ) -> Result<(), S::Error> {
        match st.update(pair, v1, v2) {
            Err(e) if is_abort_message(&e.to_string()) => {
                st.replace_fresh();
                st.update(pair, v1, v2)
            }
            other => other,
        }
    }

    /// `HmassP` flash with the corruption retry, failures labelled
    /// `operation` (`updateHmassP`).
    fn update_hmass_p(&self, p: f64, h: f64, operation: &str) -> FluidResult<PooledState<'_, S>> {
        let mut st = self.pool.take();
        self.flash(&mut st, InputPair::HmassP, h, p)
            .map_err(|e| property_error(self.name, operation, p, Some(h), &e.to_string()))?;
        Ok(st)
    }

    /// `PropsSI`: the value, or `+∞` when the flash or the read fails.
    fn props_si(&self, f: impl FnOnce(&mut S) -> Result<f64, S::Error>) -> f64 {
        let mut st = self.pool.take();
        f(&mut st).unwrap_or(f64::INFINITY)
    }

    /// `safeViscosity`: 0 for fluids without a confirmed viscosity model and
    /// for any non-finite / non-positive / failed read (inviscid limit).
    fn safe_viscosity(&self, st: &mut S) -> f64 {
        if !self.has_viscosity {
            return 0.0;
        }
        match st.viscosity() {
            Ok(v) if v.is_finite() && v > 0.0 => v,
            _ => 0.0,
        }
    }

    /// `safeConductivity`: `None` without a confirmed model or on a bad read.
    fn safe_conductivity(&self, st: &mut S) -> Option<f64> {
        if !self.has_conductivity {
            return None;
        }
        match st.conductivity() {
            Ok(k) if k.is_finite() && k > 0.0 => Some(k),
            _ => None,
        }
    }

    /// `guardSinglePhase`: a PT flash that refuses states on or inside the
    /// saturation dome.
    fn guard_single_phase(&self, p: f64, t: f64) -> FluidResult<PooledState<'_, S>> {
        let _g = PropertyGuard::new(PropertyCallKind::PtFlash);
        let mut st = self.pool.take();
        match st.update(InputPair::PT, p, t) {
            Err(e) => {
                let msg = e.to_string();
                if is_saturation_message(&msg) {
                    return Err(two_phase_error(self.name, p, t, -1.0));
                }
                if is_abort_message(&msg) {
                    // Cached state may be corrupted; retry with a fresh state.
                    st.replace_fresh();
                    if let Err(e2) = st.update(InputPair::PT, p, t) {
                        if is_saturation_message(&e2.to_string()) {
                            return Err(two_phase_error(self.name, p, t, -1.0));
                        }
                        return Err(raw(e2));
                    }
                    let q = st.q();
                    if (0.0..=1.0).contains(&q) {
                        return Err(two_phase_error(self.name, p, t, q));
                    }
                    return Ok(st);
                }
                Err(raw(e))
            }
            Ok(()) => {
                let q = st.q();
                if (0.0..=1.0).contains(&q) {
                    return Err(two_phase_error(self.name, p, t, q));
                }
                Ok(st)
            }
        }
    }

    /// `getProps`: the PT-path bundle behind `density`/`viscosity`/…; every
    /// member is read (and finite-checked) even when one is wanted.
    fn pt_props(&self, p: f64, t: f64) -> FluidResult<PTState> {
        let mut st = self.guard_single_phase(p, t)?;
        let mu = self.safe_viscosity(&mut st);
        let rho = st.rhomass();
        let h = st.hmass().map_err(raw)?;
        let u = st.umass().map_err(raw)?;
        let cp = st.cpmass().map_err(raw)?;
        let cv = st.cvmass().map_err(raw)?;
        // CoolProp can emit NaN without throwing near table edges; fail loudly
        // instead of letting a non-finite property propagate into residuals.
        if !rho.is_finite()
            || !h.is_finite()
            || !u.is_finite()
            || !cp.is_finite()
            || !cv.is_finite()
        {
            return Err(property_error(
                self.name,
                "property read (PT)",
                p,
                None,
                &format!(
                    "Non-finite property at T={} K (rho={}, h={}, u={}, cp={}, cv={})",
                    js_number_to_string(t),
                    js_number_to_string(rho),
                    js_number_to_string(h),
                    js_number_to_string(u),
                    js_number_to_string(cp),
                    js_number_to_string(cv)
                ),
            ));
        }
        Ok(PTState {
            rho,
            h,
            u,
            cp,
            cv,
            mu,
        })
    }

    fn require_positive_p(&self, operation: &str, p: f64) -> FluidResult<()> {
        if p <= 0.0 {
            return Err(property_error(
                self.name,
                operation,
                p,
                None,
                "Pressure must be positive",
            ));
        }
        Ok(())
    }

    // ---- saturation caches ----------------------------------------------------

    /// `getSatProps`.
    fn get_sat_props(&self, p: f64) -> FluidResult<SatProps> {
        let _g = PropertyGuard::new(PropertyCallKind::GetSatProps);
        self.get_sat_props_body(p)
    }

    fn get_sat_props_body(&self, p: f64) -> FluidResult<SatProps> {
        // Use exact P as key to avoid cache-induced phase flips during tiny FD
        // steps.  The cache is bounded (the exact-key set grows without bound
        // on long transients).
        let key = key_bits(p);
        if let Some(props) = self.sat_props.get(&key) {
            return Ok(props);
        }
        let mut st = self.pool.take();

        // Opportunistic satDerivs: the Q=0 / Q=1 saturation solves below are
        // exactly the updates `get_sat_derivs_body` would redo at this P, and
        // the derivative reads on a positioned state are ~1 µs each — so read
        // them here and spare it its own two PQ saturation solves.  Values are
        // bit-identical (same reads on identically-updated states).
        let want_derivs = self.sat_derivs.get(&key).is_none();

        // Saturated liquid (Q=0)
        self.flash(&mut st, InputPair::PQ, p, 0.0).map_err(raw)?;
        let tsat = st.t();
        let hf = st.hmass().map_err(raw)?;
        let rhof = st.rhomass();
        let muf = self.safe_viscosity(&mut st);
        let uf = st.umass().map_err(raw)?;
        let cpf = st.cpmass().map_err(raw)?;
        let kf = self.safe_conductivity(&mut st).unwrap_or(0.0);
        let f_d = if want_derivs {
            // On failure `get_sat_derivs` computes on demand for this fluid.
            (|| -> Result<(f64, f64, f64), S::Error> {
                Ok((
                    st.first_saturation_deriv(Param::T, Param::P)?,
                    st.first_saturation_deriv(Param::Hmass, Param::P)?,
                    st.first_saturation_deriv(Param::Dmass, Param::P)?,
                ))
            })()
            .ok()
        } else {
            None
        };

        // Saturated vapor (Q=1)
        self.flash(&mut st, InputPair::PQ, p, 1.0).map_err(raw)?;
        let hg = st.hmass().map_err(raw)?;
        let rhog = st.rhomass();
        let mug = self.safe_viscosity(&mut st);
        let ug = st.umass().map_err(raw)?;
        let cpg = st.cpmass().map_err(raw)?;
        let kg = self.safe_conductivity(&mut st).unwrap_or(0.0);
        if let Some((dt, dhf, drhof)) = f_d
            && let (Ok(dhg), Ok(drhog)) = (
                st.first_saturation_deriv(Param::Hmass, Param::P),
                st.first_saturation_deriv(Param::Dmass, Param::P),
            )
        {
            self.sat_derivs.set(
                key,
                SatDerivs {
                    dtsat: dt,
                    dhf,
                    dhg,
                    drhof,
                    drhog,
                },
            );
        }
        drop(st);

        let props = SatProps {
            tsat,
            hf,
            hg,
            rhof,
            rhog,
            muf,
            mug,
            uf,
            ug,
            cpf,
            cpg,
            kf,
            kg,
        };
        self.sat_props.set(key, props);
        Ok(props)
    }

    /// Cache-only satProps lookup: no EOS work on a miss.
    fn peek_sat_props(&self, p: f64) -> Option<SatProps> {
        self.sat_props.get(&key_bits(p))
    }

    /// `getSatDerivs`: pressure derivatives of the saturation-curve
    /// quantities at `P`, from `first_saturation_deriv` on the Q=0 / Q=1
    /// states.
    fn get_sat_derivs(&self, p: f64) -> FluidResult<SatDerivs> {
        let _g = PropertyGuard::new(PropertyCallKind::GetSatDerivs);
        let key = key_bits(p);
        if let Some(d) = self.sat_derivs.get(&key) {
            return Ok(d);
        }
        let mut st = self.pool.take();
        let mut read = |q: f64| -> FluidResult<(f64, f64, f64)> {
            self.flash(&mut st, InputPair::PQ, p, q).map_err(raw)?;
            Ok((
                st.first_saturation_deriv(Param::T, Param::P).map_err(raw)?,
                st.first_saturation_deriv(Param::Hmass, Param::P)
                    .map_err(raw)?,
                st.first_saturation_deriv(Param::Dmass, Param::P)
                    .map_err(raw)?,
            ))
        };
        let f = read(0.0)?;
        let g = read(1.0)?;
        drop(read);
        drop(st);
        let derivs = SatDerivs {
            dtsat: f.0,
            dhf: f.1,
            dhg: g.1,
            drhof: f.2,
            drhog: g.2,
        };
        self.sat_derivs.set(key, derivs);
        Ok(derivs)
    }

    /// `getSurfaceTension`: saturated-liquid σ(P) (CoolProp `I`, Q=0), cached.
    fn get_surface_tension(&self, p: f64) -> FluidResult<f64> {
        let key = key_bits(p);
        if let Some(hit) = lock(&self.surface_tension).get(&key) {
            return Ok(hit);
        }
        let sigma = self.props_si(|s| {
            s.update(InputPair::PQ, p, 0.0)?;
            s.surface_tension()
        });
        // σ → 0⁺ at the critical point is legitimate; negative/NaN is not.
        if !sigma.is_finite() || sigma < 0.0 {
            return Err(property_error(
                self.name,
                "surfaceTension",
                p,
                None,
                &format!("Invalid surface tension {}", js_number_to_string(sigma)),
            ));
        }
        lock(&self.surface_tension).set(key, sigma);
        Ok(sigma)
    }

    // ---- (P, h) partial derivatives ----------------------------------------------

    /// Read the (P, h) partials off an ALREADY HmassP-updated state.  Shared
    /// by [`single_phase_derivs`](Self::single_phase_derivs) and the eager
    /// path in `state_ph` (which has the state positioned anyway, so the reads
    /// cost <5 % of the flash).
    fn read_ph_derivs_on_state(st: &mut S, phase: FluidPhase) -> Result<PHDerivatives, S::Error> {
        // cp partials ARE supported (cp is EOS-derived, unlike viscosity —
        // validated against central FD of state_ph.cp to ≤8e-7 for all four
        // fluids × liquid/vapor/supercritical).  Read defensively anyway: a
        // failed cp partial must not break the ρ/T partials.
        let cp_partials = (|| -> Result<(f64, f64), S::Error> {
            Ok((
                st.first_partial_deriv(Param::Cpmass, Param::P, Param::Hmass)?,
                st.first_partial_deriv(Param::Cpmass, Param::Hmass, Param::P)?,
            ))
        })()
        .ok();
        Ok(PHDerivatives {
            drho_dp_h: st.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)?,
            drho_dh_p: st.first_partial_deriv(Param::Dmass, Param::Hmass, Param::P)?,
            dt_dp_h: st.first_partial_deriv(Param::T, Param::P, Param::Hmass)?,
            dt_dh_p: st.first_partial_deriv(Param::T, Param::Hmass, Param::P)?,
            dcp_dp_h: cp_partials.map(|c| c.0),
            dcp_dh_p: cp_partials.map(|c| c.1),
            phase,
        })
    }

    /// Single-phase / supercritical analytic partials via `first_partial_deriv`
    /// on an HmassP-updated state (the same update `state_ph` performs).
    fn single_phase_derivs(&self, p: f64, h: f64, phase: FluidPhase) -> FluidResult<PHDerivatives> {
        let mut st = self.pool.take();
        // Same corruption fallback as state_ph: retry once on a fresh state.
        let attempt = |st: &mut PooledState<'_, S>| -> Result<PHDerivatives, S::Error> {
            st.update(InputPair::HmassP, h, p)?;
            Self::read_ph_derivs_on_state(st, phase)
        };
        let result = match attempt(&mut st) {
            Err(e) if is_abort_message(&e.to_string()) => {
                st.replace_fresh();
                attempt(&mut st)
            }
            other => other,
        };
        result.map_err(|e| {
            property_error(
                self.name,
                "derivativesPH (single-phase)",
                p,
                Some(h),
                &e.to_string(),
            )
        })
    }

    /// Two-phase (in-dome) analytic partials, derived from the SAME
    /// homogeneous equilibrium mixture rules that `state_ph` uses:
    ///
    /// ```text
    /// x   = (h − h_f)/(h_g − h_f)
    /// 1/ρ = x/ρ_g + (1−x)/ρ_f        (harmonic/volume mixture)
    /// T   = Tsat(P)
    /// ```
    ///
    /// IMPORTANT: CoolProp's own in-dome `first_partial_deriv` uses a
    /// DIFFERENT two-phase equilibrium convention and does NOT reproduce the
    /// derivatives of this mixture density (off by a factor of ~3.7 at x=0.5
    /// for N2).  The in-dome partials are therefore assembled from
    /// `first_saturation_deriv` on the Q=0 / Q=1 states plus differentiation
    /// of the mixture algebra below; they match central finite differences of
    /// `state_ph` itself to ~1e-10.
    ///
    /// ∂/∂h at fixed P (only x varies; dx/dh = 1/(h_g − h_f)), with
    /// A(x) ≡ 1/ρ = x/ρ_g + (1−x)/ρ_f:
    ///
    /// ```text
    /// dA/dh = (1/ρ_g − 1/ρ_f)/(h_g − h_f)
    /// ∂ρ/∂h|_P = −ρ² · dA/dh
    /// ```
    ///
    /// ∂/∂P at fixed h (h_f, h_g, ρ_f, ρ_g all vary along the saturation
    /// curve; primes denote the `first_saturation_deriv` quantities):
    ///
    /// ```text
    /// x(P) = (h − h_f(P))/(h_g(P) − h_f(P))
    /// dx/dP|_h = [−h_f′ − x·(h_g′ − h_f′)] / (h_g − h_f)
    /// dA/dP|_h = (dx/dP)·(1/ρ_g − 1/ρ_f) − x·ρ_g′/ρ_g² − (1−x)·ρ_f′/ρ_f²
    /// ∂ρ/∂P|_h = −ρ² · dA/dP|_h
    /// ```
    ///
    /// T partials: T = Tsat(P) everywhere in the dome, so ∂T/∂h|_P = 0 and
    /// ∂T/∂P|_h = Tsat′(P) (the saturation-curve slope, again from
    /// `first_saturation_deriv`).
    fn two_phase_derivs(&self, p: f64, h: f64) -> FluidResult<PHDerivatives> {
        let SatProps {
            hf, hg, rhof, rhog, ..
        } = self.get_sat_props(p)?;
        let SatDerivs {
            dtsat,
            dhf,
            dhg,
            drhof,
            drhog,
        } = self.get_sat_derivs(p)?;

        // As P → Pc⁻ the dome degenerates (h_g − h_f → 0) and every division
        // below diverges.  Clamp the gap so near-critical dome states yield
        // huge-but-finite derivatives — the Newton globalization then rejects
        // or damps the step — instead of feeding NaN/∞ into the Jacobian.
        let dhfg = js_max(hg - hf, 1e-9 * js_max(js_max(hf.abs(), hg.abs()), 1.0));
        let x = (h - hf) / dhfg;
        let inv_rho = x / rhog + (1.0 - x) / rhof; // A(x) = 1/ρ
        let rho = 1.0 / inv_rho;

        // ∂ρ/∂h|_P: only the quality moves with h at fixed P.
        let da_dh = (1.0 / rhog - 1.0 / rhof) / dhfg;
        let drho_dh_p = -rho * rho * da_dh;

        // ∂ρ/∂P|_h: the saturation anchors slide along their curves with P.
        let dx_dp = (-dhf - x * (dhg - dhf)) / dhfg;
        let da_dp = dx_dp * (1.0 / rhog - 1.0 / rhof)
            - (x * drhog) / (rhog * rhog)
            - ((1.0 - x) * drhof) / (rhof * rhof);
        let drho_dp_h = -rho * rho * da_dp;

        Ok(PHDerivatives {
            drho_dp_h,
            drho_dh_p,
            dt_dp_h: dtsat,
            dt_dh_p: 0.0,
            dcp_dp_h: None,
            dcp_dh_p: None,
            phase: FluidPhase::TwoPhase,
        })
    }

    // ---- (P, h) state ------------------------------------------------------------

    /// Read the full single-phase/supercritical bundle off a state positioned
    /// at (h, P): values, u, and eager analytic partials.  u and the partials
    /// are read defensively — their failure must not fail `state_ph` (the
    /// fused entry simply stays partial and the dedicated call computes on
    /// demand).
    fn read_single_phase_ph(
        &self,
        mut st: PooledState<'_, S>,
        phase: FluidPhase,
        p: f64,
        h: f64,
        operation: &str,
    ) -> FluidResult<ComputedPh> {
        let t = st.t();
        let rho = st.rhomass();
        if !t.is_finite() || !rho.is_finite() || rho <= 0.0 {
            return Err(property_error(
                self.name,
                operation,
                p,
                Some(h),
                &format!(
                    "Non-finite state (T={}, rho={})",
                    js_number_to_string(t),
                    js_number_to_string(rho)
                ),
            ));
        }
        let mu = self.safe_viscosity(&mut st);
        let k = self.safe_conductivity(&mut st);
        let cp = st.cpmass().map_err(raw)?;
        let u = st.umass().ok().filter(|v| v.is_finite());
        let d = Self::read_ph_derivs_on_state(&mut st, phase).ok();
        Ok(ComputedPh {
            st: PHState {
                t,
                rho,
                quality: None,
                mu,
                k,
                cp: Some(cp),
                phase,
            },
            u,
            d,
        })
    }

    /// In-dome HEM mixture state + internal energy from cached satProps.
    fn dome_ph(h: f64, sat: &SatProps) -> ComputedPh {
        let SatProps {
            tsat,
            hf,
            hg,
            rhof,
            rhog,
            muf,
            mug,
            kf,
            kg,
            uf,
            ug,
            ..
        } = *sat;
        // The h_g − h_f gap collapses as P → Pc⁻ (degenerate dome); the clamp
        // keeps the quality finite there — same rationale as
        // `two_phase_derivs`.
        let dhfg = js_max(hg - hf, 1e-9 * js_max(js_max(hf.abs(), hg.abs()), 1.0));
        let x = (h - hf) / dhfg;
        let rho = 1.0 / (x / rhog + (1.0 - x) / rhof);
        let mu = 1.0 / (x / mug + (1.0 - x) / muf);
        // Thermal conductivity (optional) using McAdams-like mixture.  kf/kg
        // come from the same cached satProps read (0 when the fluid lacks a
        // conductivity model) — no extra PQ flashes here.
        let k = if kf > 0.0 && kg > 0.0 {
            Some(1.0 / (x / kg + (1.0 - x) / kf))
        } else {
            None
        };
        // u deliberately uses internalEnergyPH's historical UNCLAMPED-x
        // mixture formula so the fused entry serves internal_energy_ph
        // bit-identically.
        let u = uf + ((h - hf) / (hg - hf)) * (ug - uf);
        ComputedPh {
            st: PHState {
                t: tsat,
                rho,
                quality: Some(x),
                mu,
                k,
                cp: None,
                phase: FluidPhase::TwoPhase,
            },
            u: Some(u),
            d: None,
        }
    }

    fn compute_ph(&self, p: f64, h: f64) -> FluidResult<ComputedPh> {
        if !p.is_finite() || !h.is_finite() {
            return Err(property_error(
                self.name,
                "statePH",
                p,
                Some(h),
                "Non-finite inputs",
            ));
        }
        if p <= 0.0 {
            return Err(property_error(
                self.name,
                "statePH",
                p,
                Some(h),
                "Pressure must be positive",
            ));
        }

        // Supercritical or very near critical
        if p >= self.pc {
            let st = self.update_hmass_p(p, h, "statePH (supercritical)")?;
            return self.read_single_phase_ph(
                st,
                FluidPhase::Supercritical,
                p,
                h,
                "statePH (supercritical)",
            );
        }

        // Subcritical with satProps already cached at this exact P: the
        // inclusive region test is free.
        if let Some(sat) = self.peek_sat_props(p) {
            if h >= sat.hf && h <= sat.hg {
                return Ok(Self::dome_ph(h, &sat));
            }
            let phase = if h < sat.hf {
                FluidPhase::Liquid
            } else {
                FluidPhase::Vapor
            };
            let st = self.update_hmass_p(p, h, "statePH (single-phase)")?;
            return self.read_single_phase_ph(st, phase, p, h, "statePH (single-phase)");
        }

        // Flash-first: one HmassP flash decides the region for clearly
        // single-phase states.  Probed semantics (all four validation
        // fluids): CoolProp's two-phase window is at least as wide as the
        // solver's inclusive test at both dome edges, so a liquid/gas verdict
        // is safely single-phase; every other verdict falls back to
        // satProps + the authoritative inclusive test, leaving the dome-edge
        // branch convention unchanged.  The flash may legitimately fail where
        // the satProps path can still classify (e.g. degenerate near-critical
        // dome states); then fall through.
        let flashed = self.update_hmass_p(p, h, "statePH (single-phase)").ok();
        let flashed = match flashed {
            Some(st) => match pc_phase(st.phase()) {
                Some(phase) => {
                    return self.read_single_phase_ph(st, phase, p, h, "statePH (single-phase)");
                }
                None => Some(st),
            },
            None => None,
        };

        // Two-phase or ambiguous verdict: fetch satProps and apply the
        // authoritative inclusive test — identical branch convention to the
        // satProps-first path above.
        let sat = self.get_sat_props(p)?;
        if h >= sat.hf && h <= sat.hg {
            return Ok(Self::dome_ph(h, &sat));
        }
        let phase = if h < sat.hf {
            FluidPhase::Liquid
        } else {
            FluidPhase::Vapor
        };
        // The earlier flash is on a state of its own (get_sat_props used
        // another pooled state), so it is still valid; a failed flash is
        // repeated so its error surfaces.
        let st = match flashed {
            Some(st) => st,
            None => self.update_hmass_p(p, h, "statePH (single-phase)")?,
        };
        self.read_single_phase_ph(st, phase, p, h, "statePH (single-phase)")
    }

    fn derivatives_ph_body(
        &self,
        p: f64,
        h: f64,
        st_phase: Option<FluidPhase>,
    ) -> FluidResult<PHDerivatives> {
        if !p.is_finite() || !h.is_finite() {
            return Err(property_error(
                self.name,
                "derivativesPH",
                p,
                Some(h),
                "Non-finite inputs",
            ));
        }
        if p <= 0.0 {
            return Err(property_error(
                self.name,
                "derivativesPH",
                p,
                Some(h),
                "Pressure must be positive",
            ));
        }

        // Supercritical (single-phase branch, exactly as state_ph)
        if p >= self.pc {
            return self.single_phase_derivs(p, h, FluidPhase::Supercritical);
        }

        // Branch-locked dispatch from the fused state_ph entry (see the
        // wrapper).
        match st_phase {
            Some(FluidPhase::TwoPhase) => return self.two_phase_derivs(p, h),
            Some(phase @ (FluidPhase::Liquid | FluidPhase::Vapor)) => {
                return self.single_phase_derivs(p, h, phase);
            }
            _ => {}
        }

        // Standalone call (no state_ph entry): same region-test order as
        // compute_ph — free inclusive test when satProps is cached at this
        // exact P, flash-first phase() short-circuit otherwise, satProps
        // fallback for everything else.
        if let Some(sat) = self.peek_sat_props(p) {
            if h >= sat.hf && h <= sat.hg {
                return self.two_phase_derivs(p, h);
            }
            return self.single_phase_derivs(
                p,
                h,
                if h < sat.hf {
                    FluidPhase::Liquid
                } else {
                    FluidPhase::Vapor
                },
            );
        }

        // A failed flash falls through to the satProps path.
        if let Ok(mut flashed) = self.update_hmass_p(p, h, "derivativesPH (single-phase)")
            && let Some(phase) = pc_phase(flashed.phase())
        {
            // Failed deriv reads on the positioned state also fall through to
            // the satProps path, whose single_phase_derivs carries the retry
            // logic.
            if let Ok(d) = Self::read_ph_derivs_on_state(&mut flashed, phase) {
                return Ok(d);
            }
        }

        // Two-phase dome (inclusive bounds — boundary convention, see the
        // `derivatives_ph` doc comment)
        let SatProps { hf, hg, .. } = self.get_sat_props(p)?;
        if h >= hf && h <= hg {
            return self.two_phase_derivs(p, h);
        }
        self.single_phase_derivs(
            p,
            h,
            if h < hf {
                FluidPhase::Liquid
            } else {
                FluidPhase::Vapor
            },
        )
    }

    fn internal_energy_ph_body(&self, p: f64, h: f64) -> FluidResult<f64> {
        let hmass_p_umass = |this: &Self| -> FluidResult<f64> {
            let mut st = this.pool.take();
            let attempt = |st: &mut PooledState<'_, S>| -> Result<f64, S::Error> {
                st.update(InputPair::HmassP, h, p)?;
                st.umass()
            };
            let result = match attempt(&mut st) {
                Err(e) if is_abort_message(&e.to_string()) => {
                    st.replace_fresh();
                    attempt(&mut st)
                }
                other => other,
            };
            result.map_err(|e| {
                property_error(this.name, "internalEnergyPH", p, Some(h), &e.to_string())
            })
        };

        if p >= self.pc {
            return hmass_p_umass(self);
        }

        let SatProps { hf, hg, uf, ug, .. } = self.get_sat_props(p)?;
        if h >= hf && h <= hg {
            let x = (h - hf) / (hg - hf);
            return Ok(uf + x * (ug - uf));
        }
        hmass_p_umass(self)
    }
}

/// Output keys of the direct `PropsSI`-style queries
/// ([`RealFluid::props_si_ph`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropsSiOutput {
    /// `"T"` — temperature \[K\].
    T,
    /// `"Dmass"` — mass density [kg/m³].
    Dmass,
    /// `"Q"` — vapour quality.
    Q,
    /// `"HMASS"` — mass enthalpy \[J/kg\].
    Hmass,
    /// `"V"` — dynamic viscosity [Pa·s].
    Viscosity,
    /// `"CONDUCTIVITY"` — thermal conductivity [W/(m·K)].
    Conductivity,
    /// `"Cpmass"` — isobaric specific heat [J/(kg·K)].
    Cpmass,
}

fn finite_or(v: f64, default: f64) -> f64 {
    if v.is_finite() { v } else { default }
}

/// The `fluidModel` operation name a saturation scalar reports in its errors
/// (the TypeScript method name).
fn sat_operation(prop: SatProperty) -> &'static str {
    match prop {
        SatProperty::Tsat => "saturationTemperature",
        SatProperty::Hf => "hSatLiquid",
        SatProperty::Hg => "hSatVapor",
        SatProperty::Rhof => "rhoSatLiquid",
        SatProperty::Rhog => "rhoSatVapor",
    }
}

impl<S: EosState> EosFluid<S> {
    /// Direct, uncached `PropsSI(output, "P", p, "HMASS", h, fluid)`.  Like
    /// `PropsSI` it never fails: a rejected state yields `+∞`.  Used by the
    /// `propsSI` rung of the `safe_state_ph` cascade.
    pub fn props_si_ph(&self, output: PropsSiOutput, p: f64, h: f64) -> f64 {
        self.props_si(|s| {
            s.update(InputPair::HmassP, h, p)?;
            read_output(s, output)
        })
    }

    /// Direct, uncached `PropsSI(output, "P", p, "Q", q, fluid)`; `+∞` on
    /// failure (see [`props_si_ph`](Self::props_si_ph)).
    pub fn props_si_pq(&self, output: PropsSiOutput, p: f64, q: f64) -> f64 {
        self.props_si(|s| {
            s.update(InputPair::PQ, p, q)?;
            read_output(s, output)
        })
    }
}

impl<S: EosState> FluidModel for EosFluid<S> {
    fn metadata(&self) -> FluidMetadata<'_> {
        FluidMetadata {
            name: Some(self.name),
            backend: S::BACKEND,
            critical_pressure: self.pc,
            critical_temperature: self.tc,
            ideal_gas: None,
        }
    }

    fn capabilities(&self) -> FluidCapabilities {
        REAL_FLUID_CAPABILITIES
    }

    fn limits(&self) -> Option<FluidLimits> {
        let l = self.clamper.limits();
        let _ = self.limits_computed.set(());
        Some(l)
    }

    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        let _ = self.limits_computed.set(());
        self.clamper.clamp_to_valid_ph(p, h)
    }

    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        let _ = self.limits_computed.set(());
        self.clamper.clamp_to_valid_pt(p, t)
    }

    // ---- PT-path API (dome guard active) ----

    fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
        self.pt_props(p, t)
    }

    /// Single-update PT-path transport bundle for SUPERHEATED-VAPOR lookups.
    /// Uses `guard_single_phase` — T must be outside the two-phase dome
    /// (callers in the boiling correlations clamp `T ≥ T_sat + margin`).  `k`
    /// falls back to 0 where a conductivity model is missing.
    fn transport_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps> {
        let mut st = self.guard_single_phase(p, t)?;
        let rho = st.rhomass();
        let mu = self.safe_viscosity(&mut st);
        let cp = st.cpmass().map_err(raw)?;
        let k = self.safe_conductivity(&mut st).unwrap_or(0.0);
        Ok(TransportProps { rho, mu, cp, k })
    }

    // ---- Reporting-only properties (single-phase PT path) ----

    fn reporting_pt(&self, p: f64, t: f64, prop: ReportingProperty) -> FluidResult<f64> {
        let mut st = self.guard_single_phase(p, t)?;
        match prop {
            ReportingProperty::Entropy => safe_read(st.smass()).ok_or_else(|| {
                property_error(self.name, "entropy", p, None, "No entropy available")
            }),
            ReportingProperty::SpeedOfSound => safe_read(st.speed_sound()).ok_or_else(|| {
                property_error(self.name, "speedOfSound", p, None, "No sound-speed model")
            }),
            ReportingProperty::ThermalConductivity => {
                self.safe_conductivity(&mut st).ok_or_else(|| {
                    property_error(
                        self.name,
                        "thermalConductivity",
                        p,
                        None,
                        "No conductivity model",
                    )
                })
            }
        }
    }

    // ---- P-h state API (valid everywhere, including the two-phase dome) ----

    /// Evaluate the thermodynamic state from `(P, h)`.  Valid everywhere
    /// including inside the two-phase dome (homogeneous equilibrium mixture).
    ///
    /// Two-phase density: `1/ρ = x/ρ_g + (1−x)/ρ_f` (harmonic/volume
    /// mixture); two-phase viscosity: `1/μ = x/μ_g + (1−x)/μ_f` (McAdams).
    ///
    /// Region test order (performance): when satProps for this EXACT P are
    /// already cached the inclusive `h ∈ [h_f, h_g]` test is free and runs
    /// first.  Otherwise the HmassP flash runs FIRST and the EOS's own
    /// `phase()` verdict short-circuits clearly single-phase states (1 flash
    /// instead of 2 PQ saturation solves + 1 flash).  A miss also computes u
    /// (free `umass()` read on the positioned state; the unclamped mixture
    /// formula in the dome) and — single-phase / supercritical only — the
    /// analytic partials, so `internal_energy_ph` and `derivatives_ph` at the
    /// same key are served from the fused cache entry without re-flashing.
    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let _g = PropertyGuard::new(PropertyCallKind::StatePh);
        if perf_enabled() {
            record_ph_key(PhKeyKind::StatePh, self.name, p, h);
        }
        let key = (key_bits(p), key_bits(h));
        if let Some(e) = self.ph.get(&key)
            && let Some(st) = e.st
        {
            record_cache_hit(PhCacheKind::StatePh);
            return Ok(st);
        }
        let ComputedPh { st, u, d } = self.compute_ph(p, h)?;
        self.ph.update(key, |e| {
            e.st = Some(st);
            if u.is_some() {
                e.u = u;
            }
            if d.is_some() && e.d.is_none() {
                e.d = d;
            }
        });
        Ok(st)
    }

    /// Internal energy from `(P, h)` — valid in the dome via a single mixture
    /// call.  Usually served from the fused cache entry that `state_ph`
    /// populated at the same key (u is a free read on `state_ph`'s own flash /
    /// dome algebra).
    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64> {
        let _g = PropertyGuard::new(PropertyCallKind::InternalEnergyPh);
        if perf_enabled() {
            record_ph_key(PhKeyKind::InternalEnergyPh, self.name, p, h);
        }
        let key = (key_bits(p), key_bits(h));
        if let Some(e) = self.ph.get(&key)
            && let Some(u) = e.u
        {
            record_cache_hit(PhCacheKind::InternalEnergyPh);
            return Ok(u);
        }
        let u = self.internal_energy_ph_body(p, h)?;
        self.ph.update(key, |e| e.u = Some(u));
        Ok(u)
    }

    /// Analytic partial derivatives of `state_ph(P, h)` with respect to P and
    /// h.
    ///
    /// Region branching is LOCKED to `state_ph`: when the fused cache entry at
    /// this exact key carries `state_ph`'s phase verdict, the derivative
    /// branch dispatches on it directly; standalone calls replay `state_ph`'s
    /// region-test order (cached-satProps inclusive test, else flash-first
    /// `phase()`, else satProps fallback).  Either way
    /// `derivatives_ph(P, h).phase == state_ph(P, h).phase` at every point:
    ///
    /// 1. Single-phase / supercritical — `first_partial_deriv` on an
    ///    HmassP-updated state.
    /// 2. Two-phase (inside the dome) — analytic differentiation of the HEM
    ///    mixture rules (see `two_phase_derivs` for the derivation); built
    ///    from `first_saturation_deriv`, NOT the EOS's in-dome
    ///    `first_partial_deriv`, which uses a different two-phase convention
    ///    and does not match our mixture ρ.
    /// 3. At/near the saturation boundary — ρ(P, h) and T(P, h) have genuine
    ///    KINKS at the dome edges (e.g. ∂ρ/∂h|_P jumps from the liquid value
    ///    to the mixture value; for Water at 2 bar the jump is a factor ~2000
    ///    with a sign change).  There is no single derivative at the exact
    ///    edge, so a subgradient convention is required.  Convention chosen:
    ///    exactly at h = h_f or h = h_g — points `state_ph` classifies as
    ///    two-phase by its inclusive comparisons — the returned derivatives
    ///    are the ONE-SIDED limits taken from the TWO-PHASE (dome) side.  This
    ///    is the element of the Clarke subdifferential that is consistent with
    ///    the branch the residual function itself takes at the point, which is
    ///    the correct choice for a semismooth Newton Jacobian.  Points
    ///    arbitrarily close to the edge on either side get that side's smooth
    ///    derivative (regions 1/2).
    ///
    /// Viscosity partials are intentionally NOT provided (the CoolProp
    /// derivative machinery rejects viscosity as a derivative argument);
    /// `state_ph_dual` freezes μ.  cp partials (∂cp/∂P|_h, ∂cp/∂h|_P) ARE
    /// provided for the single-phase / supercritical branches; they are
    /// `None` in the dome, matching `state_ph`, which returns no cp there.
    fn derivatives_ph(&self, p: f64, h: f64) -> FluidResult<PHDerivatives> {
        let _g = PropertyGuard::new(PropertyCallKind::DerivativesPh);
        let key = (key_bits(p), key_bits(h));
        let cached = self.ph.get(&key);
        if let Some(e) = cached
            && let Some(d) = e.d
        {
            record_cache_hit(PhCacheKind::DerivativesPh);
            return Ok(d);
        }
        // Branch-lock: when the fused entry already carries state_ph's phase
        // verdict at this exact key, dispatch on it directly — this GUARANTEES
        // derivatives_ph(P, h).phase == state_ph(P, h).phase even in the
        // sub-ULP window where independent region tests could disagree.
        let d = self.derivatives_ph_body(p, h, cached.and_then(|e| e.st).map(|s| s.phase))?;
        self.ph.update(key, |e| e.d = Some(d));
        Ok(d)
    }

    /// Bulk read of the reporting-only properties at `(P, h)` — valid
    /// everywhere the solver state is, including inside the two-phase dome,
    /// because the flash is HmassP rather than PT.
    ///
    /// One `update` amortised over every read, and called ONCE per element per
    /// recorded step — never on the Newton hot path.  Every field is
    /// individually optional: properties that are not single-valued in the
    /// dome (cp, cv, sound speed) or that the fluid has no model for simply
    /// come back `None`.
    fn reporting_ph(&self, p: f64, h: f64) -> ReportingPropertiesPH {
        if !p.is_finite() || !h.is_finite() || p <= 0.0 {
            return ReportingPropertiesPH::default();
        }
        let _g = PropertyGuard::new(PropertyCallKind::ReportingPh);
        let mut st = self.pool.take();
        if st.update(InputPair::HmassP, h, p).is_err() {
            return ReportingPropertiesPH::default();
        }
        // Inside the dome CoolProp still answers cp / cv / conductivity with a
        // quality-weighted average of the two saturated phases.  That number
        // is not the property: isobaric cp is formally unbounded along the
        // saturation line, and a mixture has no single transport
        // conductivity.  Reporting it would be worse than reporting nothing,
        // so those fields are dropped and only the true mixture properties
        // (u, s) survive.
        let q = st.q();
        let two_phase = q.is_finite() && q > 0.0 && q < 1.0;
        let internal_energy = safe_read(st.umass());
        let entropy = safe_read(st.smass());
        if two_phase {
            return ReportingPropertiesPH {
                internal_energy,
                entropy,
                ..ReportingPropertiesPH::default()
            };
        }
        ReportingPropertiesPH {
            internal_energy,
            entropy,
            specific_heat: safe_read(st.cpmass()),
            cv: safe_read(st.cvmass()),
            thermal_conductivity: self.safe_conductivity(&mut st),
            speed_of_sound: safe_read(st.speed_sound()),
        }
    }

    // ---- inversions ----

    fn temperature_from_enthalpy(&self, p: f64, h: f64) -> FluidResult<f64> {
        let t = self.props_si(|s| {
            s.update(InputPair::HmassP, h, p)?;
            Ok(s.t())
        });
        if !t.is_finite() || t <= 0.0 {
            return Err(FluidError::Property(format!(
                "Failed to invert enthalpy for {} at P={} Pa, h={} J/kg: Invalid temperature {} from enthalpy inverse",
                self.name,
                to_exponential(p, 3),
                to_fixed(h, 2),
                js_number_to_string(t)
            )));
        }
        Ok(t)
    }

    fn temperature_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        let t = self.props_si(|s| {
            s.update(InputPair::PUmass, p, u)?;
            Ok(s.t())
        });
        if !t.is_finite() || t <= 0.0 {
            return Err(FluidError::Property(format!(
                "Failed to invert internal energy for {} at P={} Pa, u={} J/kg: Invalid temperature {} from internal-energy inverse",
                self.name,
                to_exponential(p, 3),
                to_fixed(u, 2),
                js_number_to_string(t)
            )));
        }
        Ok(t)
    }

    /// Invert `u(P, h)` → `h`.  Works in the dome and single-phase.
    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        let op = "enthalpyFromInternalEnergy";
        if !p.is_finite() || !u.is_finite() {
            return Err(property_error(
                self.name,
                op,
                p,
                Some(u),
                "Non-finite inputs",
            ));
        }
        if p <= 0.0 {
            return Err(property_error(
                self.name,
                op,
                p,
                Some(u),
                "Pressure must be positive",
            ));
        }

        // Try direct inversion P,U → H (any failure falls through to the
        // numerical search, as does a non-finite answer).
        let h_direct = self.props_si(|s| {
            s.update(InputPair::PUmass, p, u)?;
            s.hmass()
        });
        if h_direct.is_finite() {
            return Ok(h_direct);
        }

        // Numerical search: bracket then bisect on h to match u
        let limits = self.clamper.limits();
        let mut h_low = limits.hmin;
        let mut h_high = limits.hmax;
        let mut u_low = self.internal_energy_ph(p, h_low)?;
        let mut u_high = self.internal_energy_ph(p, h_high)?;

        // Ensure bracket contains target u
        if (u_low - u) * (u_high - u) > 0.0 {
            for i in 0..20 {
                if u_low > u && u_high > u {
                    h_high = h_low;
                    u_high = u_low;
                    h_low = limits.hmin - (limits.hmax - limits.hmin) * (i + 1) as f64;
                    u_low = self.internal_energy_ph(p, h_low)?;
                } else if u_low < u && u_high < u {
                    h_low = h_high;
                    u_low = u_high;
                    h_high = limits.hmax + (limits.hmax - limits.hmin) * (i + 1) as f64;
                    u_high = self.internal_energy_ph(p, h_high)?;
                } else {
                    break;
                }
            }
        }

        if (u_low - u) * (u_high - u) > 0.0 {
            return Err(property_error(
                self.name,
                op,
                p,
                Some(u),
                &format!(
                    "Cannot bracket target internal energy (uLow={}, uHigh={})",
                    js_number_to_string(u_low),
                    js_number_to_string(u_high)
                ),
            ));
        }

        // Bisection
        let mut h_mid = 0.0;
        for _ in 0..80 {
            h_mid = (h_low + h_high) / 2.0;
            let u_mid = self.internal_energy_ph(p, h_mid)?;
            if (u_mid - u).abs() < 1e-6 * js_max(1.0, u.abs()) {
                return Ok(h_mid);
            }
            if (u_mid - u) * (u_high - u) > 0.0 {
                h_high = h_mid;
                u_high = u_mid;
            } else {
                h_low = h_mid;
            }
        }
        Ok(h_mid)
    }

    fn enthalpy_pq(&self, p: f64, quality: f64) -> FluidResult<f64> {
        if quality < 0.0 || quality > 1.0 {
            return Err(property_error(
                self.name,
                "enthalpyPQ",
                p,
                None,
                &format!(
                    "Quality {} out of range [0,1]",
                    js_number_to_string(quality)
                ),
            ));
        }
        let mut st = self.pool.take();
        st.update(InputPair::PQ, p, quality).map_err(raw)?;
        st.hmass().map_err(raw)
    }

    // ---- Saturation API ----

    fn saturation(&self, p: f64) -> FluidResult<SatProps> {
        self.require_positive_p("saturationProperties", p)?;
        self.get_sat_props(p)
    }

    fn saturation_property(&self, p: f64, prop: SatProperty) -> FluidResult<f64> {
        self.require_positive_p(sat_operation(prop), p)?;
        Ok(self.get_sat_props(p)?.get(prop))
    }

    fn saturation_pressure(&self, t: f64) -> FluidResult<f64> {
        if t <= 0.0 {
            return Err(property_error(
                self.name,
                "saturationPressure",
                0.0,
                None,
                "Temperature must be positive",
            ));
        }
        let p = self.props_si(|s| {
            s.update(InputPair::QT, 0.0, t)?;
            Ok(s.p())
        });
        if !p.is_finite() || p <= 0.0 {
            return Err(property_error(
                self.name,
                "saturationPressure",
                0.0,
                None,
                &format!(
                    "Invalid saturation pressure {} at T={}",
                    js_number_to_string(p),
                    js_number_to_string(t)
                ),
            ));
        }
        Ok(p)
    }

    /// Saturated-liquid surface tension σ(P) [N/m] (CoolProp `I`, Q=0),
    /// cached.  Needed by Weber-number-based boiling correlations (e.g. the
    /// Darr–Hartwig `T_wet = 0.844·T_cr·(1 + 0.060·We_D^0.208)` rewet
    /// temperature).
    fn surface_tension(&self, p: f64) -> FluidResult<f64> {
        self.require_positive_p("surfaceTension", p)?;
        self.get_surface_tension(p)
    }

    // ---- recovery rungs of the safe_state_ph cascade ----

    /// The `freshFactory` rung of `safeStatePH`: a brand-new state flashed to
    /// `(P, h)` and read with the cascade's own (looser) conventions.
    fn fresh_state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        let mut fresh = S::new(self.pool.fluid().clone());
        fresh.update(InputPair::HmassP, h, p).map_err(raw)?;
        let q = fresh.q();
        let in_dome = (0.0..=1.0).contains(&q);
        // Phase labels exactly as the TypeScript rung computes them: it
        // compares the requested h with the flashed state's own enthalpy, so
        // every single-phase state labels as vapor up to round-off.
        let hmass = fresh.hmass().map_err(raw)?;
        let phase = if in_dome {
            FluidPhase::TwoPhase
        } else if h < hmass {
            FluidPhase::Liquid
        } else {
            FluidPhase::Vapor
        };
        // `fresh.viscosity()` / `fresh.conductivity()` raw: a failed read
        // means "fluid lacks the model".
        let mu = fresh.viscosity().unwrap_or(0.0);
        let k = fresh.conductivity().ok();
        Ok(PHState {
            t: fresh.t(),
            rho: fresh.rhomass(),
            quality: in_dome.then_some(q),
            mu,
            k,
            cp: Some(fresh.cpmass().map_err(raw)?),
            phase,
        })
    }

    /// The `propsSI` rung: `None` when the direct calls cannot produce a
    /// finite `(T, ρ)`.
    fn direct_state_ph(&self, p: f64, h: f64) -> Option<PHState> {
        let t = self.props_si_ph(PropsSiOutput::T, p, h);
        let rho = self.props_si_ph(PropsSiOutput::Dmass, p, h);
        let q = self.props_si_ph(PropsSiOutput::Q, p, h);
        if !t.is_finite() || !rho.is_finite() {
            return None;
        }
        let in_dome = (0.0..=1.0).contains(&q);
        // A failed saturated-liquid query answers +∞, which labels the state
        // liquid — as in the TypeScript.
        let phase = if in_dome {
            FluidPhase::TwoPhase
        } else if h < self.props_si_pq(PropsSiOutput::Hmass, p, 0.0) {
            FluidPhase::Liquid
        } else {
            FluidPhase::Vapor
        };
        let mu = finite_or(self.props_si_ph(PropsSiOutput::Viscosity, p, h), 0.0);
        let k = Some(self.props_si_ph(PropsSiOutput::Conductivity, p, h)).filter(|v| v.is_finite());
        let cp = Some(self.props_si_ph(PropsSiOutput::Cpmass, p, h)).filter(|v| v.is_finite());
        Some(PHState {
            t,
            rho,
            quality: in_dome.then_some(q),
            mu,
            k,
            cp,
            phase,
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn read_output<S: EosState>(s: &mut S, output: PropsSiOutput) -> Result<f64, S::Error> {
    match output {
        PropsSiOutput::T => Ok(s.t()),
        PropsSiOutput::Dmass => Ok(s.rhomass()),
        PropsSiOutput::Q => Ok(s.q()),
        PropsSiOutput::Hmass => s.hmass(),
        PropsSiOutput::Viscosity => s.viscosity(),
        PropsSiOutput::Conductivity => s.conductivity(),
        PropsSiOutput::Cpmass => s.cpmass(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abort_and_saturation_messages_are_recognised() {
        assert!(is_abort_message("Aborted(native code called abort())"));
        assert!(is_abort_message("memory access out of bounds"));
        assert!(!is_abort_message("Hmolar is below the minimum value"));
        assert!(is_saturation_message(
            "Saturation pressure [101325 Pa] corresponding to T [373.124 K] is within 1e-4 % of given p"
        ));
        assert!(is_saturation_message("not defined in the two-phase region"));
        assert!(!is_saturation_message("p is not a valid number"));
    }

    #[test]
    fn real_fluid_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RealFluid>();
    }

    #[test]
    fn property_error_text_matches_typescript() {
        let e = property_error(
            "Nitrogen",
            "statePH",
            -1.0,
            Some(1e5),
            "Pressure must be positive",
        );
        assert_eq!(
            e.to_string(),
            "Failed statePH for Nitrogen at P=-1.000e+0 Pa, h=100000.00 J/kg: Pressure must be positive"
        );
        assert_eq!(
            two_phase_error("Water", 101325.0, 373.1243, -1.0).to_string(),
            "Two-phase dome detected for Water at P=1.013e+5 Pa, T=373.12 K (quality=-1.000). Real-fluid solves are currently restricted to single-phase conditions."
        );
    }
}
