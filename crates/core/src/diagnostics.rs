//! Optional, low-overhead solver diagnostics for gradient-hazard detection.
//!
//! Two known hazards need cheap detection so a calibration study can assert
//! they are not firing during a parameter sweep:
//!
//!  1. `h_floor_clamp_count` — the `FALLBACK_H_FLOOR` (or user-supplied h
//!     floor) clamp in `evaluate_convection_h` is a hard `max(floor, h_raw)`.
//!     When it binds, the correlation's gradient w.r.t. its coefficients (and
//!     w.r.t. the state) is exactly zero — a clipped gradient that silently
//!     flattens any calibration objective.
//!
//!  2. `state_ph_fallback_count` — `safe_state_ph`'s cascading fallback chain.
//!     Tiers 1–3 (fresh state, direct property call, saturation-dome analytic)
//!     are slower but physically correct; tier 4 (`last_resort`) returns a
//!     PHYSICALLY WRONG but finite state purely to keep the solver alive. The
//!     solver snapshots this counter around every solve attempt and refuses to
//!     certify an attempt during which it advanced, so a fabricated value can
//!     never reach a state reported as converged.
//!
//! # Design (differs from the TS module-level globals)
//!
//! Counters are **thread-local**: each thread has its own set, reset and
//! snapshot by free functions with the TS names in snake_case. A solve is
//! attributed to the thread that runs it (the solvers are single-threaded), so
//! no locking is needed, recording stays one increment on the rare
//! clamp/fallback paths, and parallel test threads cannot see each other's
//! counts. Snapshot on the thread that ran the solve:
//!
//! ```
//! use openflume_core::diagnostics::*;
//! reset_solver_diagnostics();
//! record_h_floor_clamp();
//! assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 1);
//! ```
//!
//! If a solver is ever parallelised, workers must hand their snapshots back to
//! the coordinating thread (`SolverDiagnostics::merge` adds two snapshots).

use serde::{Deserialize, Serialize};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatePhFallbackTiers {
    /// Tier 1: recovered via a fresh EOS state after a cached-state abort.
    pub fresh_factory: u64,
    /// Tier 2: recovered via direct property calls.
    pub props_si: u64,
    /// Tier 3: recovered via analytic saturation-dome reconstruction (physically correct).
    pub saturation_dome: u64,
    /// Tier 4: physically-wrong finite placeholder (`{T:300, rho:100, ...}`) — results corrupted.
    pub last_resort: u64,
}

/// Which tier of `safe_state_ph` recovered the evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatePhFallbackTier {
    FreshFactory,
    PropsSi,
    SaturationDome,
    LastResort,
}

/// Darr–Hartwig validity-clamp counters (see `darr_hartwig`).
///
/// The LH2 set is fit to a validity envelope (Darr & Hartwig 2020, NTRS
/// 20190029114). When the local state leaves that envelope the evaluation
/// CLAMPS into a defensible value and counts here — never silently
/// extrapolating:
///
/// - `relin`: Re_l,in clamped into [1e4, 1e6] (fit: 18,400–433,000).
/// - `twet_crit`: T_wet clamped to ≤ T_cr (Weber blow-up / γ → 0).
/// - `tvap_limit`: T_v clamped to the property package's vapor ceiling.
/// - `front_distance`: L (distance from quench front) floored at 0.05 m —
///   fires routinely AT the rewet front node; informational.
/// - `regime_collapse`: T_sat + 2 K ≥ T_wet,eff (near-critical): T_DNB shifted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DarrHartwigValidityClamps {
    pub relin: u64,
    pub twet_crit: u64,
    pub tvap_limit: u64,
    pub front_distance: u64,
    pub regime_collapse: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DarrHartwigValidityClamp {
    Relin,
    TwetCrit,
    TvapLimit,
    FrontDistance,
    RegimeCollapse,
}

/// Darr–Hartwig 2020 (`darr_hartwig` correlation model) guard counters.
///
/// - `property_failure_count`: a property evaluation failed; fallback h floor used.
/// - `missing_wall_temp_count`: the conductor's wall (non-fluid) endpoint has
///   no solid temperature (e.g. fluid–fluid conductor); fallback h.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DarrHartwigDiagnostics {
    pub validity_clamps: DarrHartwigValidityClamps,
    pub property_failure_count: u64,
    pub missing_wall_temp_count: u64,
}

/// TT-WF (`tt_wf` correlation model) counters — proposed two-temperature /
/// wetted-fraction chilldown closure.
///
/// The local evaluator is PURE and reports every guard/limiter event in its
/// result; the caller maps them onto these counters via
/// [`record_tt_wf_evaluation`]. Cost is one increment per event, only on the
/// rare paths.
///
/// - `f_wet_clamp_count`: proposed f_w pulled back into \[0,1\] by the bounded
///   update (normal at front arrival/departure; a high
///   rate signals dt ≫ front-transit time).
/// - `latch_set_count`/`latch_clear_count`: rewet-hysteresis latch transitions
///   at accepted steps (chatter detector: oscillating
///   T_w inside ΔT_h must NOT produce repeated transitions).
/// - `invalid_input_count`: an evaluation was rejected (non-finite or
///   non-physical input) — never silently repaired.
/// - `energy_limiter_count`/`supply_limiter_count`: which front-speed ceiling
///   bound the advance (u_E < u_L ⇒ energy; u_L ≤ u_E ⇒
///   liquid supply). 'none' is not counted.
/// - `not_integrated_count`: LEGACY Phase-1 guard counter; must stay 0 forever
///   — kept so old snapshots keep their shape and any
///   regression to the guard is loud.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtWfDiagnostics {
    pub f_wet_clamp_count: u64,
    pub latch_set_count: u64,
    pub latch_clear_count: u64,
    pub invalid_input_count: u64,
    pub energy_limiter_count: u64,
    pub supply_limiter_count: u64,
    pub not_integrated_count: u64,
}

/// Counter selector for [`record_tt_wf_event`] (the TS `keyof TtWfDiagnostics`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TtWfEvent {
    FWetClamp,
    LatchSet,
    LatchClear,
    InvalidInput,
    EnergyLimiter,
    SupplyLimiter,
    NotIntegrated,
}

/// Fluid-front transport counters (the transported cryogenic-front /
/// liquid-availability state gating the TT-WF dry side).
///
/// - `bounds_clamp_count`: the backward-Euler/upwind commit solved a value
///   outside \[0,1\] by MORE than the roundoff guard (1e-12) and was clamped
///   — a NON-conservative correction. The scheme is bounded by construction
///   at a converged accepted step, so this MUST be 0 in every nominal run;
///   any occurrence is a loud signal of an unconverged committed step or a bug.
/// - `invalid_input_count`: a commit was rejected (non-finite mdot/mass/a or
///   non-positive dt) and the previous accepted state was kept — never
///   silently repaired.
/// - `commit_count`: accepted-step commits (ONE per accepted step). Compared
///   against the recorded history length by the immutability tests: a commit
///   during a Newton iteration or a rejected adaptive trial would inflate
///   this beyond the number of accepted steps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidFrontDiagnostics {
    pub bounds_clamp_count: u64,
    pub invalid_input_count: u64,
    pub commit_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FluidFrontEvent {
    BoundsClamp,
    InvalidInput,
    Commit,
}

/// Lookups of the tabular real-fluid backend (`params.backend = "tabular"`,
/// `openflume_heos::tabular`): EOS updates answered by the tables, and those
/// passed to HEOS, per reason (`openflume_heos::FallbackReason`).
///
/// A fallback is not an error: HEOS answers the state, so the value is the
/// HEOS value.  The counts say how much of a solve ran on the tables (its
/// speed) and where it did not (near-critical band, cells HEOS cannot
/// tabulate, phase boundaries, states outside the tables).  Updates answered
/// by the adapter's own `(P, h)` / saturation caches never reach the backend
/// and are not counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabularBackendDiagnostics {
    /// Updates answered from the tables.
    pub table_hits: u64,
    /// Outside the tabulated strips / temperature bounds; PT below the
    /// triple pressure.
    pub out_of_range: u64,
    /// Near-critical band (and saturation inputs above the tabulated
    /// saturation limit).
    pub critical_band: u64,
    /// A cell HEOS could not compute or the cell-centre check rejected.
    pub invalid_cell: u64,
    /// PT on the saturation curve; pseudo-pure states near the dome.
    pub phase_boundary: u64,
    /// An input pair the tables do not serve.
    pub unsupported_input: u64,
}

impl TabularBackendDiagnostics {
    /// Updates answered by HEOS.
    pub fn fallbacks(&self) -> u64 {
        self.out_of_range
            + self.critical_band
            + self.invalid_cell
            + self.phase_boundary
            + self.unsupported_input
    }

    /// Every update the backend received.
    pub fn lookups(&self) -> u64 {
        self.table_hits + self.fallbacks()
    }

    /// Nothing was recorded (no tabular fluid in the solve).
    pub fn is_empty(&self) -> bool {
        self.lookups() == 0
    }

    /// `(camelCase reason, count)` for every fallback reason.
    pub fn fallback_reasons(&self) -> [(&'static str, u64); 5] {
        [
            ("outOfRange", self.out_of_range),
            ("criticalBand", self.critical_band),
            ("invalidCell", self.invalid_cell),
            ("phaseBoundary", self.phase_boundary),
            ("unsupportedInput", self.unsupported_input),
        ]
    }

    fn merge(&self, o: &Self) -> Self {
        TabularBackendDiagnostics {
            table_hits: self.table_hits + o.table_hits,
            out_of_range: self.out_of_range + o.out_of_range,
            critical_band: self.critical_band + o.critical_band,
            invalid_cell: self.invalid_cell + o.invalid_cell,
            phase_boundary: self.phase_boundary + o.phase_boundary,
            unsupported_input: self.unsupported_input + o.unsupported_input,
        }
    }
}

/// How the tabular backend answered one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabularLookup {
    Table,
    OutOfRange,
    CriticalBand,
    InvalidCell,
    PhaseBoundary,
    UnsupportedInput,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolverDiagnostics {
    /// # times the convection-h floor clamp bound the raw correlation value.
    pub h_floor_clamp_count: u64,
    pub state_ph_fallback_count: StatePhFallbackTiers,
    pub darr_hartwig: DarrHartwigDiagnostics,
    pub tt_wf: TtWfDiagnostics,
    pub fluid_front: FluidFrontDiagnostics,
    /// Absent from the serialised snapshot when no tabular fluid ran, so the
    /// HEOS / analytic snapshot keeps its shape.
    #[serde(default, skip_serializing_if = "TabularBackendDiagnostics::is_empty")]
    pub tabular: TabularBackendDiagnostics,
}

impl SolverDiagnostics {
    /// Field-wise sum, for combining snapshots taken on different threads.
    pub fn merge(&self, o: &SolverDiagnostics) -> SolverDiagnostics {
        let (a, b) = (self, o);
        SolverDiagnostics {
            h_floor_clamp_count: a.h_floor_clamp_count + b.h_floor_clamp_count,
            state_ph_fallback_count: StatePhFallbackTiers {
                fresh_factory: a.state_ph_fallback_count.fresh_factory
                    + b.state_ph_fallback_count.fresh_factory,
                props_si: a.state_ph_fallback_count.props_si + b.state_ph_fallback_count.props_si,
                saturation_dome: a.state_ph_fallback_count.saturation_dome
                    + b.state_ph_fallback_count.saturation_dome,
                last_resort: a.state_ph_fallback_count.last_resort
                    + b.state_ph_fallback_count.last_resort,
            },
            darr_hartwig: DarrHartwigDiagnostics {
                validity_clamps: DarrHartwigValidityClamps {
                    relin: a.darr_hartwig.validity_clamps.relin
                        + b.darr_hartwig.validity_clamps.relin,
                    twet_crit: a.darr_hartwig.validity_clamps.twet_crit
                        + b.darr_hartwig.validity_clamps.twet_crit,
                    tvap_limit: a.darr_hartwig.validity_clamps.tvap_limit
                        + b.darr_hartwig.validity_clamps.tvap_limit,
                    front_distance: a.darr_hartwig.validity_clamps.front_distance
                        + b.darr_hartwig.validity_clamps.front_distance,
                    regime_collapse: a.darr_hartwig.validity_clamps.regime_collapse
                        + b.darr_hartwig.validity_clamps.regime_collapse,
                },
                property_failure_count: a.darr_hartwig.property_failure_count
                    + b.darr_hartwig.property_failure_count,
                missing_wall_temp_count: a.darr_hartwig.missing_wall_temp_count
                    + b.darr_hartwig.missing_wall_temp_count,
            },
            tt_wf: TtWfDiagnostics {
                f_wet_clamp_count: a.tt_wf.f_wet_clamp_count + b.tt_wf.f_wet_clamp_count,
                latch_set_count: a.tt_wf.latch_set_count + b.tt_wf.latch_set_count,
                latch_clear_count: a.tt_wf.latch_clear_count + b.tt_wf.latch_clear_count,
                invalid_input_count: a.tt_wf.invalid_input_count + b.tt_wf.invalid_input_count,
                energy_limiter_count: a.tt_wf.energy_limiter_count + b.tt_wf.energy_limiter_count,
                supply_limiter_count: a.tt_wf.supply_limiter_count + b.tt_wf.supply_limiter_count,
                not_integrated_count: a.tt_wf.not_integrated_count + b.tt_wf.not_integrated_count,
            },
            fluid_front: FluidFrontDiagnostics {
                bounds_clamp_count: a.fluid_front.bounds_clamp_count
                    + b.fluid_front.bounds_clamp_count,
                invalid_input_count: a.fluid_front.invalid_input_count
                    + b.fluid_front.invalid_input_count,
                commit_count: a.fluid_front.commit_count + b.fluid_front.commit_count,
            },
            tabular: a.tabular.merge(&b.tabular),
        }
    }
}

thread_local! {
    static COUNTERS: RefCell<SolverDiagnostics> = RefCell::new(SolverDiagnostics::default());
}

fn with(f: impl FnOnce(&mut SolverDiagnostics)) {
    COUNTERS.with(|c| f(&mut c.borrow_mut()));
}

pub fn record_h_floor_clamp() {
    with(|c| c.h_floor_clamp_count += 1);
}

pub fn record_state_ph_fallback(tier: StatePhFallbackTier) {
    with(|c| {
        let t = &mut c.state_ph_fallback_count;
        match tier {
            StatePhFallbackTier::FreshFactory => t.fresh_factory += 1,
            StatePhFallbackTier::PropsSi => t.props_si += 1,
            StatePhFallbackTier::SaturationDome => t.saturation_dome += 1,
            StatePhFallbackTier::LastResort => t.last_resort += 1,
        }
    });
}

pub fn record_darr_hartwig_validity_clamp(kind: DarrHartwigValidityClamp) {
    with(|c| {
        let v = &mut c.darr_hartwig.validity_clamps;
        match kind {
            DarrHartwigValidityClamp::Relin => v.relin += 1,
            DarrHartwigValidityClamp::TwetCrit => v.twet_crit += 1,
            DarrHartwigValidityClamp::TvapLimit => v.tvap_limit += 1,
            DarrHartwigValidityClamp::FrontDistance => v.front_distance += 1,
            DarrHartwigValidityClamp::RegimeCollapse => v.regime_collapse += 1,
        }
    });
}

pub fn record_darr_hartwig_property_failure() {
    with(|c| c.darr_hartwig.property_failure_count += 1);
}

pub fn record_darr_hartwig_missing_wall_temp() {
    with(|c| c.darr_hartwig.missing_wall_temp_count += 1);
}

/// Record one TT-WF counter event (see [`TtWfDiagnostics`] for meanings).
pub fn record_tt_wf_event(kind: TtWfEvent) {
    with(|c| {
        let t = &mut c.tt_wf;
        match kind {
            TtWfEvent::FWetClamp => t.f_wet_clamp_count += 1,
            TtWfEvent::LatchSet => t.latch_set_count += 1,
            TtWfEvent::LatchClear => t.latch_clear_count += 1,
            TtWfEvent::InvalidInput => t.invalid_input_count += 1,
            TtWfEvent::EnergyLimiter => t.energy_limiter_count += 1,
            TtWfEvent::SupplyLimiter => t.supply_limiter_count += 1,
            TtWfEvent::NotIntegrated => t.not_integrated_count += 1,
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TtWfLatchTransition {
    None,
    Set,
    Cleared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TtWfLimiter {
    None,
    Energy,
    Supply,
}

/// The fields of a TT-WF evaluation outcome that the counters read. The
/// `tt_wf` module is not ported yet (and `diagnostics` must not depend on it),
/// so its port builds this summary from its own outcome type — `ok: false`
/// for an invalid-input outcome (all other fields then ignored).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TtWfEvaluationSummary {
    pub ok: bool,
    pub f_wet_clamped: bool,
    pub latch_transition: TtWfLatchTransition,
    /// `proposedState.rewetLatched`.
    pub rewet_latched: bool,
    pub r_front: f64,
    pub limiter: TtWfLimiter,
}

/// Map one TT-WF evaluation outcome (pure, returns flags) onto the counters.
/// Caller-side helper, exactly like the Darr–Hartwig `clamps` mapping in
/// `correlations`: the evaluator itself stays pure.
///   `ok == false`           → `invalid_input_count`
///   `f_wet_clamped`         → `f_wet_clamp_count`
///   latch set/cleared       → `latch_set_count` / `latch_clear_count`
///   limiter energy/supply (only when the front actually advances, i.e. latch
///   true and `r_front > 0`) → `energy_limiter_count` / `supply_limiter_count`
///
/// Caller discipline: call ONLY from the accepted-step commit, once per
/// conductor per accepted step — so these counters track accepted-time events,
/// never Newton-iteration or rejected-trial proposals. The D-H validity clamps
/// of a TT-WF evaluation are mapped separately on the h-map path
/// ([`record_darr_hartwig_validity_clamp`], per evaluation — as for
/// Darr–Hartwig).
pub fn record_tt_wf_evaluation(outcome: &TtWfEvaluationSummary) {
    with(|c| {
        if !outcome.ok {
            c.tt_wf.invalid_input_count += 1;
            return;
        }
        if outcome.f_wet_clamped {
            c.tt_wf.f_wet_clamp_count += 1;
        }
        match outcome.latch_transition {
            TtWfLatchTransition::Set => c.tt_wf.latch_set_count += 1,
            TtWfLatchTransition::Cleared => c.tt_wf.latch_clear_count += 1,
            TtWfLatchTransition::None => {}
        }
        if outcome.rewet_latched && outcome.r_front > 0.0 {
            match outcome.limiter {
                TtWfLimiter::Energy => c.tt_wf.energy_limiter_count += 1,
                TtWfLimiter::Supply => c.tt_wf.supply_limiter_count += 1,
                TtWfLimiter::None => {}
            }
        }
    });
}

/// Record one fluid-front transport counter event (see [`FluidFrontDiagnostics`]).
pub fn record_fluid_front_event(kind: FluidFrontEvent) {
    with(|c| {
        let f = &mut c.fluid_front;
        match kind {
            FluidFrontEvent::BoundsClamp => f.bounds_clamp_count += 1,
            FluidFrontEvent::InvalidInput => f.invalid_input_count += 1,
            FluidFrontEvent::Commit => f.commit_count += 1,
        }
    });
}

/// Record how the tabular backend answered one EOS update.  One increment
/// per update, on the calling thread (the solve's thread).
pub fn record_tabular_lookup(kind: TabularLookup) {
    with(|c| {
        let t = &mut c.tabular;
        match kind {
            TabularLookup::Table => t.table_hits += 1,
            TabularLookup::OutOfRange => t.out_of_range += 1,
            TabularLookup::CriticalBand => t.critical_band += 1,
            TabularLookup::InvalidCell => t.invalid_cell += 1,
            TabularLookup::PhaseBoundary => t.phase_boundary += 1,
            TabularLookup::UnsupportedInput => t.unsupported_input += 1,
        }
    });
}

/// Copy of the current thread's counters.
pub fn get_solver_diagnostics() -> SolverDiagnostics {
    COUNTERS.with(|c| *c.borrow())
}

/// Zero the current thread's counters.
pub fn reset_solver_diagnostics() {
    with(|c| *c = SolverDiagnostics::default());
}
