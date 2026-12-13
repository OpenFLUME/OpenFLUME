//! Opt-in exact-attribution profiler for real-fluid solves.
//!
//! Off by default: hot paths take one thread-local flag check. Enable around a
//! solve from a study script — never from the product UI. Timers use
//! [`web_time::Instant`], which is `std::time::Instant` on native targets and
//! `performance.now()` on `wasm32-unknown-unknown` (where `std`'s clock panics),
//! so the same code runs natively and in the browser worker.
//!
//! Property time is reentrant: nested `get_sat_props`-inside-`state_ph` does
//! not double-count wall. Call counts still increment at every entry.
//!
//! # Design (differs from the TS module-level globals)
//!
//! The TS profiler is a set of module globals. Here the state is
//! **thread-local**: each thread has its own enabled flag and accumulators, and
//! a solve is attributed to the thread that runs it (the solvers are
//! single-threaded). This keeps the profiler thread-safe with no locking on the
//! hot path and, as a side effect, isolates parallel test threads from each
//! other. Enable, run and snapshot on the same thread. The enter/leave pairs
//! also have RAII guards ([`PropertyGuard`], [`DenseSolveGuard`],
//! [`JacobianGuard`]) so early returns cannot unbalance the depth counters.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use web_time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyCallKind {
    StatePh,
    DerivativesPh,
    InternalEnergyPh,
    GetSatProps,
    GetSatDerivs,
    PtFlash,
    ReportingPh,
    Other,
}

/// Entry points backed by a bounded LRU value cache in `fluids::real_fluid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhCacheKind {
    StatePh,
    DerivativesPh,
    InternalEnergyPh,
}

/// Which `state_ph`-like entry's exact (P, h) keys are being recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhKeyKind {
    StatePh,
    InternalEnergyPh,
}

/// Per-kind call counters (the TS `Record<PropertyCallKind, number>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PropertyCallCounts {
    pub state_ph: u64,
    pub derivatives_ph: u64,
    pub internal_energy_ph: u64,
    pub get_sat_props: u64,
    pub get_sat_derivs: u64,
    pub pt_flash: u64,
    pub reporting_ph: u64,
    pub other: u64,
}

impl PropertyCallCounts {
    pub fn get(&self, kind: PropertyCallKind) -> u64 {
        match kind {
            PropertyCallKind::StatePh => self.state_ph,
            PropertyCallKind::DerivativesPh => self.derivatives_ph,
            PropertyCallKind::InternalEnergyPh => self.internal_energy_ph,
            PropertyCallKind::GetSatProps => self.get_sat_props,
            PropertyCallKind::GetSatDerivs => self.get_sat_derivs,
            PropertyCallKind::PtFlash => self.pt_flash,
            PropertyCallKind::ReportingPh => self.reporting_ph,
            PropertyCallKind::Other => self.other,
        }
    }

    fn bump(&mut self, kind: PropertyCallKind) {
        match kind {
            PropertyCallKind::StatePh => self.state_ph += 1,
            PropertyCallKind::DerivativesPh => self.derivatives_ph += 1,
            PropertyCallKind::InternalEnergyPh => self.internal_energy_ph += 1,
            PropertyCallKind::GetSatProps => self.get_sat_props += 1,
            PropertyCallKind::GetSatDerivs => self.get_sat_derivs += 1,
            PropertyCallKind::PtFlash => self.pt_flash += 1,
            PropertyCallKind::ReportingPh => self.reporting_ph += 1,
            PropertyCallKind::Other => self.other += 1,
        }
    }
}

/// Per-kind LRU cache-hit counters (the TS `Record<PHCacheKind, number>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheHitCounts {
    pub state_ph: u64,
    pub derivatives_ph: u64,
    pub internal_energy_ph: u64,
}

impl CacheHitCounts {
    pub fn get(&self, kind: PhCacheKind) -> u64 {
        match kind {
            PhCacheKind::StatePh => self.state_ph,
            PhCacheKind::DerivativesPh => self.derivatives_ph,
            PhCacheKind::InternalEnergyPh => self.internal_energy_ph,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JacobianBuilds {
    pub hybrid: u64,
    pub fd: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JacobianKind {
    Hybrid,
    Fd,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerfSnapshot {
    /// Inclusive wall of every instrumented property entry (reentrant), ms.
    pub property_ms: f64,
    pub dense_solve_ms: f64,
    pub dense_solve_calls: u64,
    pub property_calls: PropertyCallCounts,
    /// Calls answered from the bounded LRU value caches (`real_fluid`) —
    /// these entries never reached the EOS. Realized hit rate for a kind is
    /// `cache_hits[kind] / property_calls[kind]`.
    pub cache_hits: CacheHitCounts,
    pub residual_calls: u64,
    pub residual_calls_in_jacobian: u64,
    pub jacobian_builds: JacobianBuilds,
    /// Distinct (fluid, P, h) IEEE keys seen by `state_ph` (recorded at entry,
    /// cache hits included). The exact-key ceiling on the LRU hit rate is
    /// `1 - unique_state_ph / property_calls.state_ph` (0 when there were no
    /// `state_ph` calls).
    pub unique_state_ph: usize,
    pub unique_internal_energy_ph: usize,
    /// Custom-correlation h evaluations.
    pub custom_h_evals: u64,
    /// Inclusive wall of those evaluations (property calls included), ms.
    pub custom_h_ms: f64,
    /// Transient outer loops short-circuited on an exact limit cycle
    /// (`solver::outer_cycle`), and the outer iterations that skipped.
    pub outer_cycle_short_circuits: u64,
    pub outer_iters_skipped: u64,
}

/// Options for [`set_perf_enabled_with`].
#[derive(Clone, Copy, Debug)]
pub struct PerfOptions {
    /// Whether [`record_ph_key`] keeps the exact-key sets behind
    /// `unique_state_ph` / `unique_internal_energy_ph`. Those sets grow by one
    /// entry per distinct (P, h) — millions on a long transient, enough to
    /// drive the heap into thrash — so long timing runs switch them off.
    pub track_unique_keys: bool,
}

impl Default for PerfOptions {
    fn default() -> Self {
        PerfOptions {
            track_unique_keys: true,
        }
    }
}

#[derive(Default)]
struct State {
    track_unique_keys: bool,
    property_start: Option<Instant>,
    property_depth: u32,
    dense_start: Option<Instant>,
    dense_depth: u32,
    jacobian_depth: u32,
    snap: PerfSnapshot,
    state_ph_keys: HashSet<String>,
    internal_energy_ph_keys: HashSet<String>,
}

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static STATE: RefCell<State> = RefCell::new(State { track_unique_keys: true, ..State::default() });
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Whether the profiler is on for this thread (the TS `perfEnabled`).
#[inline]
pub fn perf_enabled() -> bool {
    ENABLED.with(Cell::get)
}

/// Enable/disable for this thread and reset all accumulators; unique-key
/// tracking on.
pub fn set_perf_enabled(on: bool) {
    set_perf_enabled_with(on, PerfOptions::default());
}

pub fn set_perf_enabled_with(on: bool, options: PerfOptions) {
    ENABLED.with(|e| e.set(on));
    with(|s| s.track_unique_keys = options.track_unique_keys);
    reset_perf();
}

/// Clear accumulators (the enabled flag and tracking option are kept).
pub fn reset_perf() {
    with(|s| {
        s.property_start = None;
        s.property_depth = 0;
        s.dense_start = None;
        s.dense_depth = 0;
        s.jacobian_depth = 0;
        s.snap = PerfSnapshot::default();
        s.state_ph_keys.clear();
        s.internal_energy_ph_keys.clear();
    });
}

pub fn enter_property(kind: PropertyCallKind) {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        s.snap.property_calls.bump(kind);
        if s.property_depth == 0 {
            s.property_start = Some(Instant::now());
        }
        s.property_depth += 1;
    });
}

pub fn leave_property() {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        if s.property_depth == 0 {
            return;
        }
        s.property_depth -= 1;
        if s.property_depth == 0
            && let Some(t) = s.property_start.take()
        {
            s.snap.property_ms += ms_since(t);
        }
    });
}

pub fn record_cache_hit(kind: PhCacheKind) {
    if !perf_enabled() {
        return;
    }
    with(|s| match kind {
        PhCacheKind::StatePh => s.snap.cache_hits.state_ph += 1,
        PhCacheKind::DerivativesPh => s.snap.cache_hits.derivatives_ph += 1,
        PhCacheKind::InternalEnergyPh => s.snap.cache_hits.internal_energy_ph += 1,
    });
}

/// Record the exact (fluid, P, h) key of a `state_ph`-like call. Keys compare
/// by IEEE bits with `-0 ≡ 0` and all NaNs equal, matching the TS string keys
/// (`String(-0) === "0"`).
pub fn record_ph_key(kind: PhKeyKind, fluid_name: &str, p: f64, h: f64) {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        if !s.track_unique_keys {
            return;
        }
        let canon = |x: f64| -> u64 {
            if x == 0.0 {
                0
            } else if x.is_nan() {
                f64::NAN.to_bits()
            } else {
                x.to_bits()
            }
        };
        let key = format!("{fluid_name}\0{}\0{}", canon(p), canon(h));
        match kind {
            PhKeyKind::StatePh => s.state_ph_keys.insert(key),
            PhKeyKind::InternalEnergyPh => s.internal_energy_ph_keys.insert(key),
        };
    });
}

pub fn enter_dense_solve() {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        s.snap.dense_solve_calls += 1;
        if s.dense_depth == 0 {
            s.dense_start = Some(Instant::now());
        }
        s.dense_depth += 1;
    });
}

pub fn leave_dense_solve() {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        if s.dense_depth == 0 {
            return;
        }
        s.dense_depth -= 1;
        if s.dense_depth == 0
            && let Some(t) = s.dense_start.take()
        {
            s.snap.dense_solve_ms += ms_since(t);
        }
    });
}

pub fn record_residual_eval() {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        s.snap.residual_calls += 1;
        if s.jacobian_depth > 0 {
            s.snap.residual_calls_in_jacobian += 1;
        }
    });
}

pub fn enter_jacobian(kind: JacobianKind) {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        match kind {
            JacobianKind::Hybrid => s.snap.jacobian_builds.hybrid += 1,
            JacobianKind::Fd => s.snap.jacobian_builds.fd += 1,
        }
        s.jacobian_depth += 1;
    });
}

pub fn leave_jacobian() {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        if s.jacobian_depth > 0 {
            s.jacobian_depth -= 1;
        }
    });
}

/// Record one custom-h evaluation that took `ms` wall (inclusive).
pub fn record_custom_h(ms: f64) {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        s.snap.custom_h_evals += 1;
        s.snap.custom_h_ms += ms;
    });
}

/// Record one exact limit-cycle short-circuit that skipped `skipped`
/// replayed outer iterations.
pub fn record_outer_cycle_short_circuit(skipped: u64) {
    if !perf_enabled() {
        return;
    }
    with(|s| {
        s.snap.outer_cycle_short_circuits += 1;
        s.snap.outer_iters_skipped += skipped;
    });
}

/// Copy of the current accumulators.
pub fn get_perf_snapshot() -> PerfSnapshot {
    with(|s| {
        let mut snap = s.snap.clone();
        snap.unique_state_ph = s.state_ph_keys.len();
        snap.unique_internal_energy_ph = s.internal_energy_ph_keys.len();
        snap
    })
}

/// Enters a property call; leaves it on drop.
#[must_use]
pub struct PropertyGuard(());

impl PropertyGuard {
    pub fn new(kind: PropertyCallKind) -> Self {
        enter_property(kind);
        PropertyGuard(())
    }
}

impl Drop for PropertyGuard {
    fn drop(&mut self) {
        leave_property();
    }
}

/// Enters a dense solve; leaves it on drop.
#[must_use]
pub struct DenseSolveGuard(());

impl DenseSolveGuard {
    pub fn new() -> Self {
        enter_dense_solve();
        DenseSolveGuard(())
    }
}

impl Default for DenseSolveGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DenseSolveGuard {
    fn drop(&mut self) {
        leave_dense_solve();
    }
}

/// Opens a Jacobian build; closes it on drop.
#[must_use]
pub struct JacobianGuard(());

impl JacobianGuard {
    pub fn new(kind: JacobianKind) -> Self {
        enter_jacobian(kind);
        JacobianGuard(())
    }
}

impl Drop for JacobianGuard {
    fn drop(&mut self) {
        leave_jacobian();
    }
}
