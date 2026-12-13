//! Port of `realFluid.test.ts` (scientific tier): property spot checks, cp/cv/h
//! consistency, inverse robustness, the two-phase guard, reporting
//! properties, the supported-fluid list, and the bounded exact-key caches.
//!
//! The network-level cases (steady/transient solves over real fluids, the
//! `validateNetwork` cases) are `#[ignore]`d stubs naming the TypeScript case.
//!
//! Tolerances are the TypeScript ones.  Where the TypeScript compared against
//! a CoolProp/NIST literal at 0.5 %, the same literal and bar is used: they
//! are physical sanity bars, independent of the EOS port's ~1e-12 agreement
//! (see `real_fluid_golden.rs`).

use openflume_core::fluids::{
    FluidError, FluidModel, FluidPhase, GenCacheMap, LruMap, PROPERTY_CACHE_CAPACITY, RealFluid,
    RealFluidApi, SUPPORTED_REAL_FLUIDS, create_fluid_model,
};
use openflume_core::perf::{get_perf_snapshot, set_perf_enabled};
use openflume_core::schema::FluidModelKind;

/// vitest `toBeCloseTo(expected, digits)`: `|a − b| < 10^−digits / 2`.
fn close_to(got: f64, want: f64, digits: i32) -> bool {
    (got - want).abs() < 10f64.powi(-digits) / 2.0
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

mod property_spot_checks {
    use super::*;

    #[test]
    fn n2o_at_244_26_k_5_5158_mpa_liquid_density_matches_coolprop_within_0_5_percent() {
        let fluid = RealFluid::new("NitrousOxide").unwrap();
        let rho = fluid.density(5.5158e6, 244.26).unwrap();
        // CoolProp HEOS NitrousOxide @ 244.26 K, 5.5158 MPa → 1047.86 kg/m³
        assert!(rel(rho, 1047.856) < 0.005);
    }

    #[test]
    fn n2o_saturation_pressure_at_244_26_k_matches_coolprop_within_0_5_percent() {
        let fluid = RealFluid::new("NitrousOxide").unwrap();
        // CoolProp: PropsSI('P','T',244.26,'Q',0,'NitrousOxide') → 1.3652 MPa
        let psat = 1.365235e6;
        let t_sat_back = fluid.saturation_temperature(psat).unwrap();
        assert!(rel(t_sat_back, 244.26) < 0.005);
    }

    #[test]
    fn n2o_critical_properties_within_1_percent() {
        let fluid = RealFluid::new("NitrousOxide").unwrap();
        // CoolProp: Tcrit = 309.5207 K, Pcrit = 7.2448 MPa
        assert!(rel(fluid.critical_temperature(), 309.5207) < 0.01);
        assert!(rel(fluid.critical_pressure(), 7.2448e6) < 0.01);
    }

    #[test]
    fn n2_at_300_k_101_325_kpa_matches_nist_within_0_5_percent() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        assert!(rel(fluid.density(101325.0, 300.0).unwrap(), 1.1382) < 0.005);
    }

    #[test]
    fn n2_at_300_k_10_mpa_matches_spike_report_within_2_percent() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        // Spike report measured 111.725; brief said ~112.9. Use spike value.
        assert!(rel(fluid.density(10e6, 300.0).unwrap(), 111.725) < 0.02);
    }

    #[test]
    fn co2_at_300_k_5_mpa_matches_nist_within_0_5_percent() {
        let fluid = RealFluid::new("CarbonDioxide").unwrap();
        assert!(rel(fluid.density(5e6, 300.0).unwrap(), 128.398) < 0.005);
    }

    #[test]
    fn water_at_300_k_101_325_kpa_matches_nist_within_0_5_percent() {
        let fluid = RealFluid::new("Water").unwrap();
        let rho = fluid.density(101325.0, 300.0).unwrap();
        let mu = fluid.viscosity(101325.0, 300.0).unwrap();
        assert!(rel(rho, 996.56) < 0.005);
        assert!(rel(mu, 8.54e-4) < 0.005);
    }

    #[test]
    fn helium_at_300_k_1_mpa_is_single_phase_and_finite() {
        let fluid = RealFluid::new("Helium").unwrap();
        assert!(fluid.density(1e6, 300.0).unwrap() > 0.0);
        assert!(fluid.viscosity(1e6, 300.0).unwrap() > 0.0);
        assert!(fluid.cp(1e6, 300.0).unwrap() > 0.0);
    }

    #[test]
    fn oxygen_at_300_k_101_325_kpa_matches_nist_within_0_5_percent() {
        let fluid = RealFluid::new("Oxygen").unwrap();
        assert!(rel(fluid.density(101325.0, 300.0).unwrap(), 1.30069) < 0.005);
    }
}

mod cp_cv_h_consistency {
    use super::*;

    #[test]
    fn finite_difference_cp_matches_coolprop_cp_within_1_percent() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let (p, t, dt) = (101325.0, 300.0, 0.1);
        let h1 = fluid.enthalpy(p, t).unwrap();
        let h2 = fluid.enthalpy(p, t + dt).unwrap();
        let cp_fd = (h2 - h1) / dt;
        let cp_cp = fluid.cp(p, t).unwrap();
        assert!((cp_fd - cp_cp).abs() / cp_cp < 0.01);
    }

    #[test]
    fn finite_difference_cv_matches_coolprop_cv_within_1_percent() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let (p, t, dt) = (101325.0, 300.0, 0.1);
        let u1 = fluid.internal_energy(p, t).unwrap();
        let u2 = fluid.internal_energy(p, t + dt).unwrap();
        let cv_fd = (u2 - u1) / dt;
        let cv_cp = fluid.cv(p, t).unwrap();
        assert!((cv_fd - cv_cp).abs() / cv_cp < 0.01);
    }
}

mod inverse_robustness {
    use super::*;

    fn roundtrips(name: &str, pressures: &[f64], temps: &[f64]) {
        let fluid = RealFluid::new(name).unwrap();
        for &p in pressures {
            for &t in temps {
                let h = fluid.enthalpy(p, t).unwrap();
                let t_inv = fluid.temperature_from_enthalpy(p, h).unwrap();
                assert!((t_inv - t).abs() < 1e-6, "{name} T→h→T at {p} Pa, {t} K");
                let u = fluid.internal_energy(p, t).unwrap();
                let t_inv = fluid.temperature_from_internal_energy(p, u).unwrap();
                assert!((t_inv - t).abs() < 1e-6, "{name} T→u→T at {p} Pa, {t} K");
            }
        }
    }

    #[test]
    fn nitrogen_round_trips_below_1e_6_k() {
        roundtrips("Nitrogen", &[1e5, 5e6, 10e6], &[250.0, 300.0, 350.0, 400.0]);
    }

    #[test]
    fn oxygen_round_trips_below_1e_6_k() {
        roundtrips("Oxygen", &[1e5, 5e6], &[250.0, 300.0, 350.0]);
    }

    #[test]
    fn carbon_dioxide_round_trips_below_1e_6_k() {
        roundtrips("CarbonDioxide", &[5e6, 10e6], &[300.0, 350.0, 400.0]);
    }

    #[test]
    fn water_round_trips_below_1e_6_k() {
        roundtrips("Water", &[1e5, 10e6], &[300.0, 350.0, 400.0]);
    }

    #[test]
    fn helium_round_trips_below_1e_6_k() {
        roundtrips("Helium", &[1e5, 1e6], &[250.0, 300.0, 350.0]);
    }
}

mod two_phase_guard {
    use super::*;

    #[test]
    fn errors_clearly_when_evaluating_water_at_saturation_temperature() {
        let fluid = RealFluid::new("Water").unwrap();
        // At the exact saturation temperature for 1 atm the EOS rejects the PT
        // flash with a saturation error.  Our guard maps it to a
        // two-phase-dome error.
        let err = fluid.density(101325.0, 373.1243).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, FluidError::Property(_)));
        assert!(msg.contains("Two-phase dome"), "{msg}");
        assert!(msg.contains("1.013e+5"), "{msg}");
        assert!(msg.contains("373.12"), "{msg}");
    }

    #[test]
    #[ignore = "pending: solver port (solveSteady propagates the two-phase error through initialization)"]
    fn propagates_two_phase_error_through_solver_initialization() {
        unimplemented!("RealFluid two-phase guard › propagates through solver initialization");
    }
}

mod reporting_properties_ph {
    use super::*;

    fn water() -> RealFluid {
        RealFluid::new("Water").unwrap()
    }

    #[test]
    fn reads_the_full_property_set_in_single_phase() {
        let f = water();
        let p = 5e6;
        let props = f.reporting_properties_ph(p, f.enthalpy(p, 300.0).unwrap());
        // Subcooled water at 5 MPa, 300 K: u ≈ h − P/ρ, cp ≈ 4.17 kJ/(kg·K),
        // k ≈ 0.61 W/(m·K), a ≈ 1510 m/s, s ≈ 392 J/(kg·K).
        assert!(close_to(props.internal_energy.unwrap(), 112150.0, -1));
        assert!(close_to(props.entropy.unwrap(), 391.7, 0));
        assert!(close_to(props.specific_heat.unwrap(), 4167.0, -1));
        assert!(close_to(props.thermal_conductivity.unwrap(), 0.612, 2));
        assert!(close_to(props.speed_of_sound.unwrap(), 1509.8, 0));
    }

    #[test]
    fn publishes_only_the_mixture_additive_properties_inside_the_dome() {
        let f = water();
        let p = 101325.0;
        let sat = f.saturation_properties(p).unwrap();
        let h = 0.5 * (sat.hf + sat.hg);
        let props = f.reporting_properties_ph(p, h);
        // u and s are mass-weighted averages of the two phases, so they mean
        // something at x = 0.5; cp, cv, k and the sound speed do not.
        assert!(props.internal_energy.unwrap() > 0.0);
        assert!(props.entropy.unwrap() > 0.0);
        assert_eq!(props.specific_heat, None);
        assert_eq!(props.cv, None);
        assert_eq!(props.thermal_conductivity, None);
        assert_eq!(props.speed_of_sound, None);
    }

    #[test]
    fn returns_nothing_rather_than_failing_for_an_impossible_state() {
        let f = water();
        let empty = openflume_core::fluids::ReportingPropertiesPH::default();
        assert_eq!(f.reporting_properties_ph(f64::NAN, 1e5), empty);
        assert_eq!(f.reporting_properties_ph(-1.0, 1e5), empty);
        // must not panic
        let _ = f.reporting_properties_ph(1e5, 1e12);
    }
}

mod validation {
    use super::*;

    #[test]
    #[ignore = "pending: validate port (requires fluidName for realFluid)"]
    fn requires_fluid_name_for_real_fluid() {
        unimplemented!("RealFluid validation › requires fluidName for realFluid");
    }

    #[test]
    #[ignore = "pending: validate port (rejects unsupported fluidName)"]
    fn rejects_unsupported_fluid_name_through_validate_network() {
        unimplemented!("RealFluid validation › rejects unsupported fluidName");
    }

    #[test]
    fn rejects_an_unsupported_fluid_name_when_constructing() {
        // R134a was the historical "unsupported" probe — it is a valid HEOS
        // fluid and is now ACCEPTED (see fluid_catalogue.rs).  Use a name
        // outside the catalogue for the rejection path.
        let err = RealFluid::new("Unobtanium").unwrap_err();
        assert!(matches!(err, FluidError::UnknownFluid { .. }));
        assert!(
            err.to_string()
                .contains("Unsupported real fluid \"Unobtanium\"")
        );
        assert!(RealFluid::new("R134a").is_ok());
    }

    #[test]
    fn supports_para_hydrogen_ortho_hydrogen_is_discoverable_but_gated_by_validation() {
        // Added for the NBS LH2 calibration points (calibration protocol
        // §3.1.6): ParaHydrogen passes the full RealFluid path (thermo +
        // transport), while OrthoHydrogen has NO viscosity/conductivity model:
        // it stays out of the curated favorites, appears in the picker
        // catalogue marked ⚠, and validateNetwork rejects it with a clear
        // zero-transport error (a solve would silently zero friction/HTC).
        // Guard both directions.
        assert!(SUPPORTED_REAL_FLUIDS.contains(&"ParaHydrogen"));
        assert!(!SUPPORTED_REAL_FLUIDS.contains(&"OrthoHydrogen"));

        let f = RealFluid::new("ParaHydrogen").unwrap();
        // NBS-9264's published saturation temperature at 74.97 psia lies on
        // the PARA-hydrogen vapor-pressure curve: measured para Tsat = 27.292
        // K vs published 27.006 K (Δ +0.286 K; calibration protocol §3.1.6).
        let t_sat = f.saturation_temperature(74.97 * 6894.757293168).unwrap();
        assert!((t_sat - 27.2916).abs() < 0.01);
        // Transport properties exist (the OrthoHydrogen disqualifier).
        let ph = f.state_ph(1e6, f.enthalpy_pt(1e6, 25.0).unwrap()).unwrap();
        assert_eq!(ph.phase, FluidPhase::Liquid);
        assert!(ph.mu > 0.0);
        assert!(ph.k.unwrap() > 0.0);
        assert!(ph.cp.unwrap() > 0.0);
    }

    #[test]
    #[ignore = "pending: validate port (ParaHydrogen validateNetwork == [])"]
    fn para_hydrogen_validates_clean() {
        unimplemented!("RealFluid validation › supports ParaHydrogen: validateNetwork == []");
    }

    #[test]
    fn constructing_a_real_fluid_model_needs_no_global_initialisation() {
        // TS: `createFluidModel("realFluid", …)` does not throw once
        // initRealFluids ran.  There is no async init in Rust: it always works.
        let mut params = indexmap::IndexMap::new();
        params.insert(
            "fluidName".to_string(),
            openflume_core::schema::FluidParamValue::Text("Nitrogen".into()),
        );
        let m = create_fluid_model(FluidModelKind::RealFluid, None, Some(&params)).unwrap();
        assert!(m.as_real().is_some());
        assert_eq!(m.as_real().unwrap().fluid_name(), "Nitrogen");
    }
}

/// Bounded exact-pressure property caches (2026-08-07 OOM fix — the D-H
/// 161.72 psia long-horizon run died in `Runtime_MapGrow` because the exact-P
/// keyed caches grew by one entry per (node, step, call-site)).
mod property_cache_bounding {
    use super::*;

    #[test]
    fn lru_map_evicts_least_recently_used_beyond_capacity_and_refreshes_recency_on_get() {
        let mut m = LruMap::new(3);
        m.set("a", 1);
        m.set("b", 2);
        m.set("c", 3);
        assert_eq!(m.get(&"a"), Some(1)); // a now most-recent
        m.set("d", 4); // evicts b (oldest untouched)
        assert_eq!(m.get(&"b"), None);
        assert_eq!(m.get(&"a"), Some(1));
        assert_eq!(m.get(&"c"), Some(3));
        assert_eq!(m.get(&"d"), Some(4));
        m.set("e", 5); // evicts a
        assert_eq!(m.get(&"a"), None);
        assert_eq!(m.len(), 3);
        // re-set of an existing key must not grow the map
        m.set("c", 30);
        assert_eq!(m.len(), 3);
        assert_eq!(m.get(&"c"), Some(30));
    }

    #[test]
    fn lru_map_rejects_non_positive_capacity() {
        let r = std::panic::catch_unwind(|| LruMap::<u64, u64>::new(0));
        assert!(r.is_err());
    }

    #[test]
    fn gen_cache_map_stays_bounded_promotes_hot_keys_and_bulk_evicts_cold_ones() {
        let mut m = GenCacheMap::new(8); // generations of 4
        for i in 0..100u64 {
            m.set(i, i * 10);
            m.get(&0); // key 0 stays hot: promoted back to young on every access
            assert!(m.len() <= 8);
        }
        assert_eq!(m.get(&0), Some(0)); // hot key survived 100 inserts
        assert_eq!(m.get(&1), None); // cold key was bulk-evicted
        assert_eq!(m.get(&99), Some(990)); // recent keys still present
        let r = std::panic::catch_unwind(|| GenCacheMap::<u64, u64>::new(1));
        assert!(r.is_err());
    }

    #[test]
    fn saturation_and_surface_tension_caches_stay_bounded_under_a_pressure_sweep() {
        let f = RealFluid::new("ParaHydrogen").unwrap();
        // 3× the capacity worth of distinct pressures across the subcritical range
        let n = 3 * PROPERTY_CACHE_CAPACITY;
        for i in 0..n {
            let p = 1.2e5 + (9e5 * i as f64) / n as f64; // distinct exact doubles
            f.saturation_properties(p).unwrap();
            f.surface_tension(p).unwrap();
        }
        let sizes = f.cache_sizes();
        assert!(sizes.sat_prop_cache <= PROPERTY_CACHE_CAPACITY);
        assert!(sizes.surface_tension_cache <= PROPERTY_CACHE_CAPACITY);
        assert!(sizes.sat_deriv_cache <= PROPERTY_CACHE_CAPACITY);
        // and the cache still returns correct values after evictions
        // (recompute path): published Tsat at 74.97 psia = 27.2916 K
        let t_sat = f.saturation_temperature(74.97 * 6894.757293168).unwrap();
        assert!((t_sat - 27.2916).abs() < 0.01);
    }

    #[test]
    fn state_ph_value_cache_stays_bounded_hits_by_exact_key_and_recomputes_bit_exactly_after_eviction()
     {
        let f = RealFluid::new("Nitrogen").unwrap();
        let p = 2e6;
        let h0 = f.enthalpy_pt(p, 100.0).unwrap(); // subcooled liquid
        let first = f.state_ph(p, h0).unwrap();

        // A repeat of the exact key is a cache hit (TS: the SAME frozen object).
        set_perf_enabled(true);
        let again = f.state_ph(p, h0).unwrap();
        let hits = get_perf_snapshot().cache_hits.state_ph;
        set_perf_enabled(false);
        assert_eq!(again, first);
        assert_eq!(hits, 1);

        // Overflow the cache with distinct exact (P, h) keys…
        let n = PROPERTY_CACHE_CAPACITY + 64;
        for i in 0..n {
            f.state_ph(p, h0 + i as f64).unwrap(); // 1 J/kg apart: distinct exact doubles, same phase
        }
        assert!(f.cache_sizes().ph_cache <= PROPERTY_CACHE_CAPACITY);
        // …then the evicted key recomputes to a bit-identical value (the
        // recompute is a miss: no hit is recorded).
        set_perf_enabled(true);
        let recomputed = f.state_ph(p, h0).unwrap();
        let hits = get_perf_snapshot().cache_hits.state_ph;
        set_perf_enabled(false);
        assert_eq!(hits, 0, "the evicted key must be recomputed, not served");
        assert_eq!(recomputed, first);
    }
}

mod solver_level {
    macro_rules! pending {
        ($($name:ident: $why:literal => $what:literal,)*) => {$(
            #[test]
            #[ignore = $why]
            fn $name() {
                unimplemented!($what);
            }
        )*};
    }
    pending! {
        water_pipe_network_real_mdots_match_incompressible_within_1_percent:
            "pending: solver port" => "RealFluid solver-level: water pipe network (steady)",
        n2_high_pressure_orifice_real_mdot_differs_from_ideal_gas_in_direction_of_density_ratio:
            "pending: solver port" => "RealFluid solver-level: N2 high-pressure orifice (steady)",
        n2_orifice_chokes_mdot_independent_of_p_down_below_r_star:
            "pending: solver port" => "RealFluid solver-level: N2 orifice chokes (steady)",
        n2_tank_blowdown_matches_rk4_reference_on_the_eos_within_2_percent_and_shows_cooling:
            "pending: transient port" => "RealFluid solver-level: N2 tank blowdown transient vs RK4",
        co2_energy_mixing_outlet_enthalpy_equals_flow_weighted_mean_within_0_1_percent:
            "pending: solver port" => "RealFluid solver-level: CO2 energy mixing (steady)",
    }
}
