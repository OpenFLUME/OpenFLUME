//! Port of src/core/__tests__/diagnostics.test.ts (scientific tier).
//!
//! Baseline for the calibration pre-flight diagnostics (`diagnostics.rs`).
//!
//! Two gradient hazards are counted:
//!   1. `h_floor_clamp_count` — the FALLBACK_H_FLOOR clamp in
//!      `evaluate_convection_h`; while it binds, the correlation gradient
//!      w.r.t. its coefficients is exactly zero (clipped).
//!   2. `state_ph_fallback_count` — `safe_state_ph`'s fallback tiers; the
//!      `last_resort` tier returns a physically-wrong finite state and
//!      silently corrupts results if it ever fires.
//!
//! The counter-API case runs now (counters are thread-local, so the parallel
//! test threads cannot disturb each other). The baseline chilldown case
//! drives a real transient solve; the h-floor case runs against recorded
//! real-fluid properties (`support::recorded`) and live.

mod support;

use openflume_core::components::SharedFluid;
use openflume_core::correlations::{FALLBACK_H_FLOOR, evaluate_convection_h};
use openflume_core::fluids::FluidModelExt;
use openflume_core::schema::CorrelationModel;
use support::corr::{cond, ctx_ab, live, named, recorded, state};

use openflume_core::diagnostics::{
    DarrHartwigValidityClamp, FluidFrontEvent, SolverDiagnostics, StatePhFallbackTier,
    StatePhFallbackTiers, TtWfEvaluationSummary, TtWfEvent, TtWfLatchTransition, TtWfLimiter,
    get_solver_diagnostics, record_darr_hartwig_missing_wall_temp,
    record_darr_hartwig_property_failure, record_darr_hartwig_validity_clamp,
    record_fluid_front_event, record_h_floor_clamp, record_state_ph_fallback,
    record_tt_wf_evaluation, record_tt_wf_event, reset_solver_diagnostics,
};

mod solver_diagnostics_counters {
    use super::*;

    #[test]
    fn counter_api_record_snapshot_is_a_copy_reset() {
        reset_solver_diagnostics();
        record_h_floor_clamp();
        record_state_ph_fallback(StatePhFallbackTier::LastResort);
        record_state_ph_fallback(StatePhFallbackTier::PropsSi);
        record_state_ph_fallback(StatePhFallbackTier::PropsSi);
        let snap = get_solver_diagnostics();
        assert_eq!(snap.h_floor_clamp_count, 1);
        assert_eq!(snap.state_ph_fallback_count.last_resort, 1);
        assert_eq!(snap.state_ph_fallback_count.props_si, 2);
        // Snapshot is a deep copy — mutating it must not touch the live counters
        let mut snap = snap;
        snap.h_floor_clamp_count = 999;
        snap.state_ph_fallback_count.last_resort = 999;
        assert_eq!(snap.h_floor_clamp_count, 999);
        let snap2 = get_solver_diagnostics();
        assert_eq!(snap2.h_floor_clamp_count, 1);
        assert_eq!(snap2.state_ph_fallback_count.last_resort, 1);
        reset_solver_diagnostics();
        let snap3 = get_solver_diagnostics();
        assert_eq!(snap3.h_floor_clamp_count, 0);
        assert_eq!(
            snap3.state_ph_fallback_count,
            StatePhFallbackTiers::default()
        );
        assert_eq!(snap3, SolverDiagnostics::default());
    }

    #[test]
    fn every_counter_family_increments_the_right_field_and_resets() {
        reset_solver_diagnostics();
        record_state_ph_fallback(StatePhFallbackTier::FreshFactory);
        record_state_ph_fallback(StatePhFallbackTier::SaturationDome);
        for k in [
            DarrHartwigValidityClamp::Relin,
            DarrHartwigValidityClamp::TwetCrit,
            DarrHartwigValidityClamp::TvapLimit,
            DarrHartwigValidityClamp::FrontDistance,
            DarrHartwigValidityClamp::RegimeCollapse,
        ] {
            record_darr_hartwig_validity_clamp(k);
        }
        record_darr_hartwig_validity_clamp(DarrHartwigValidityClamp::Relin);
        record_darr_hartwig_property_failure();
        record_darr_hartwig_missing_wall_temp();
        record_darr_hartwig_missing_wall_temp();
        for e in [
            TtWfEvent::FWetClamp,
            TtWfEvent::LatchSet,
            TtWfEvent::LatchClear,
            TtWfEvent::InvalidInput,
            TtWfEvent::EnergyLimiter,
            TtWfEvent::SupplyLimiter,
            TtWfEvent::NotIntegrated,
        ] {
            record_tt_wf_event(e);
        }
        record_fluid_front_event(FluidFrontEvent::BoundsClamp);
        record_fluid_front_event(FluidFrontEvent::Commit);
        record_fluid_front_event(FluidFrontEvent::Commit);
        let d = get_solver_diagnostics();
        assert_eq!(d.state_ph_fallback_count.fresh_factory, 1);
        assert_eq!(d.state_ph_fallback_count.saturation_dome, 1);
        assert_eq!(d.darr_hartwig.validity_clamps.relin, 2);
        assert_eq!(d.darr_hartwig.validity_clamps.twet_crit, 1);
        assert_eq!(d.darr_hartwig.validity_clamps.tvap_limit, 1);
        assert_eq!(d.darr_hartwig.validity_clamps.front_distance, 1);
        assert_eq!(d.darr_hartwig.validity_clamps.regime_collapse, 1);
        assert_eq!(d.darr_hartwig.property_failure_count, 1);
        assert_eq!(d.darr_hartwig.missing_wall_temp_count, 2);
        assert_eq!(d.tt_wf.f_wet_clamp_count, 1);
        assert_eq!(d.tt_wf.latch_set_count, 1);
        assert_eq!(d.tt_wf.latch_clear_count, 1);
        assert_eq!(d.tt_wf.invalid_input_count, 1);
        assert_eq!(d.tt_wf.energy_limiter_count, 1);
        assert_eq!(d.tt_wf.supply_limiter_count, 1);
        assert_eq!(d.tt_wf.not_integrated_count, 1);
        assert_eq!(d.fluid_front.bounds_clamp_count, 1);
        assert_eq!(d.fluid_front.invalid_input_count, 0);
        assert_eq!(d.fluid_front.commit_count, 2);
        // merge adds field-wise
        let m = d.merge(&d);
        assert_eq!(m.fluid_front.commit_count, 4);
        assert_eq!(m.darr_hartwig.validity_clamps.relin, 4);
        reset_solver_diagnostics();
        assert_eq!(get_solver_diagnostics(), SolverDiagnostics::default());
    }

    #[test]
    fn tt_wf_evaluation_mapping() {
        reset_solver_diagnostics();
        let base = TtWfEvaluationSummary {
            ok: true,
            f_wet_clamped: false,
            latch_transition: TtWfLatchTransition::None,
            rewet_latched: false,
            r_front: 0.0,
            limiter: TtWfLimiter::None,
        };
        // invalid input: only invalid_input_count, other flags ignored
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            ok: false,
            f_wet_clamped: true,
            latch_transition: TtWfLatchTransition::Set,
            ..base
        });
        let d = get_solver_diagnostics().tt_wf;
        assert_eq!(
            (
                d.invalid_input_count,
                d.f_wet_clamp_count,
                d.latch_set_count
            ),
            (1, 0, 0)
        );
        // clamps and latch transitions
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            f_wet_clamped: true,
            latch_transition: TtWfLatchTransition::Set,
            ..base
        });
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            latch_transition: TtWfLatchTransition::Cleared,
            ..base
        });
        // limiters count only when the front advances (latched and r_front > 0)
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            rewet_latched: true,
            r_front: 0.5,
            limiter: TtWfLimiter::Energy,
            ..base
        });
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            rewet_latched: true,
            r_front: 0.5,
            limiter: TtWfLimiter::Supply,
            ..base
        });
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            rewet_latched: true,
            r_front: 0.0,
            limiter: TtWfLimiter::Energy,
            ..base
        });
        record_tt_wf_evaluation(&TtWfEvaluationSummary {
            rewet_latched: false,
            r_front: 0.5,
            limiter: TtWfLimiter::Supply,
            ..base
        });
        let d = get_solver_diagnostics().tt_wf;
        assert_eq!(d.invalid_input_count, 1);
        assert_eq!(d.f_wet_clamp_count, 1);
        assert_eq!(d.latch_set_count, 1);
        assert_eq!(d.latch_clear_count, 1);
        assert_eq!(d.energy_limiter_count, 1);
        assert_eq!(d.supply_limiter_count, 1);
        reset_solver_diagnostics();
    }

    #[test]
    fn counters_are_per_thread() {
        reset_solver_diagnostics();
        record_h_floor_clamp();
        std::thread::spawn(|| {
            assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 0);
            record_h_floor_clamp();
            record_h_floor_clamp();
            assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 2);
        })
        .join()
        .unwrap();
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 1);
        reset_solver_diagnostics();
    }

    #[test]
    fn serialises_with_the_ts_field_names() {
        let v = serde_json::to_value(SolverDiagnostics::default()).unwrap();
        assert_eq!(v["hFloorClampCount"], 0);
        assert_eq!(v["statePhFallbackCount"]["lastResort"], 0);
        assert_eq!(v["darrHartwig"]["validityClamps"]["regimeCollapse"], 0);
        assert_eq!(v["ttWf"]["notIntegratedCount"], 0);
        assert_eq!(v["fluidFront"]["commitCount"], 0);
    }

    /// Real-fluid water, Dittus–Boelter, zero flow (G = 0): Nu = 3.66 (laminar
    /// floor of the correlation) with k ≈ 0.6 W/mK and D = 1 m gives
    /// hRaw ≈ 2.2 W/m²K < FALLBACK_H_FLOOR = 5, so the clamp must bind.
    fn h_floor_clamp_binds(fluid: SharedFluid) {
        reset_solver_diagnostics();
        let c = cond(named(CorrelationModel::DittusBoelter, 1.0), 1.0);
        let ctx = ctx_ab(fluid.clone(), true);
        let (p, t) = (1e5, 300.0);
        let h_node = fluid.enthalpy_pt(p, t).unwrap();
        let s = state("A", p, t, Some(h_node), &[0.0]);
        let h = evaluate_convection_h(&c, &ctx, &s, None, None).unwrap();
        assert_eq!(h, FALLBACK_H_FLOOR); // clamped up to the floor
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 1);
        // A second evaluation at healthy flow must NOT bind the clamp
        let s_flow = state("A", p, t, Some(h_node), &[5.0]);
        let h_flow = evaluate_convection_h(&c, &ctx, &s_flow, None, None).unwrap();
        assert!(h_flow > FALLBACK_H_FLOOR);
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 1);
        reset_solver_diagnostics();
    }

    /// Runs against the recorded CoolProp properties of the TypeScript run
    /// (`support::recorded`); the live-model twin is below.
    #[test]
    fn h_floor_clamp_counter_fires_when_the_clamp_binds_zero_baseline_is_not_vacuous() {
        h_floor_clamp_binds(recorded("water"));
    }

    #[test]
    fn h_floor_clamp_counter_fires_when_the_clamp_binds_zero_baseline_is_not_vacuous_live() {
        h_floor_clamp_binds(live("Water"));
    }

    #[test]
    fn baseline_standard_two_phase_chilldown_run_at_nominal_parameters_all_counters_zero() {
        // TS runs this under RUN_SLOW (~125 s with the retry cascade); the Rust
        // solver takes well under a second, so it runs in the normal tier.
        // Counters are thread-local, so parallel test threads cannot disturb it.
        reset_solver_diagnostics();
        let res = support::solve::transient(&support::audit::audit_chilldown_config());
        assert!(res.converged);
        let diag = get_solver_diagnostics();
        // The h-floor clamp never binds: Miropolskii/Dittus–Boelter h stays above
        // FALLBACK_H_FLOOR for the whole run.
        assert_eq!(diag.h_floor_clamp_count, 0);
        // safe_state_ph never leaves the primary path — in particular the
        // physically-wrong last-resort tier never fires.
        assert_eq!(
            diag.state_ph_fallback_count,
            StatePhFallbackTiers::default()
        );
    }
}
