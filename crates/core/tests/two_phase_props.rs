//! Port of `twoPhaseProps.test.ts` (scientific tier): saturation anchors,
//! `state_ph` dome behaviour (homogeneous equilibrium mixture), round-trip
//! consistency, `internal_energy_ph` / `enthalpy_from_internal_energy`,
//! McAdams viscosity, error handling and the `state_ph` latency contract.

use openflume_core::math::DetMath;
use std::time::Instant;

use openflume_core::fluids::{FluidModel, FluidModelExt, FluidPhase, RealFluid};
use openflume_heos::{HeosState, InputPair};

/// vitest `toBeCloseTo(expected, digits)`: `|a − b| < 10^−digits / 2`.
fn close_to(got: f64, want: f64, digits: i32) -> bool {
    (got - want).abs() < 10f64.dpowi(-digits) / 2.0
}

mod saturation_anchors_nist_anchored {
    use super::*;

    #[test]
    fn n2_at_101_325_kpa_tsat_77_355_k_hfg_198_8_kj_kg_rhof_806_1_rhog_4_612() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let p = 101325.0;
        let t_sat = fluid.saturation_temperature(p).unwrap();
        let hf = fluid.h_sat_liquid(p).unwrap();
        let hg = fluid.h_sat_vapor(p).unwrap();
        let rhof = fluid.rho_sat_liquid(p).unwrap();
        let rhog = fluid.rho_sat_vapor(p).unwrap();

        assert!(close_to(t_sat, 77.355, 1));
        let hfg = hg - hf;
        assert!(close_to(hfg / 1000.0, 198.8, 0)); // ±0.5% ≈ ±1 kJ/kg
        assert!(close_to(rhof, 806.1, 0)); // ±0.5% ≈ ±4 kg/m³
        assert!(close_to(rhog, 4.612, 1)); // ±0.5% ≈ ±0.02
    }

    #[test]
    fn water_at_101_325_kpa_tsat_373_12_k_hfg_2256_5_kj_kg() {
        let fluid = RealFluid::new("Water").unwrap();
        let p = 101325.0;
        let t_sat = fluid.saturation_temperature(p).unwrap();
        let hfg = fluid.h_sat_vapor(p).unwrap() - fluid.h_sat_liquid(p).unwrap();
        assert!(close_to(t_sat, 373.12, 1));
        assert!(close_to(hfg / 1000.0, 2256.5, 0));
    }

    #[test]
    fn hydrogen_at_516_8_kpa_74_97_psia_tsat_27_1_k_hfg_report_measured() {
        let fluid = RealFluid::new("Hydrogen").unwrap();
        let p = 516.8e3;
        let t_sat = fluid.saturation_temperature(p).unwrap();
        let hfg = fluid.h_sat_vapor(p).unwrap() - fluid.h_sat_liquid(p).unwrap();
        // NBS chilldown paper reference: Tsat ≈ 27.1 K at 74.97 psia
        assert!(close_to(t_sat, 27.1, 0)); // ±0.5% ≈ ±0.14 K
        // Actual EOS value for hydrogen at this condition
        assert!(close_to(hfg / 1000.0, 369.0, 0)); // measured ~369 kJ/kg
    }

    #[test]
    fn co2_at_3_mpa_tsat_267_6_k() {
        let fluid = RealFluid::new("CarbonDioxide").unwrap();
        assert!(close_to(
            fluid.saturation_temperature(3e6).unwrap(),
            267.6,
            0
        )); // ±0.5% ≈ ±1.3 K
    }
}

mod state_ph_dome_behavior {
    use super::*;

    #[test]
    fn n2_at_101_325_kpa_h_hf_plus_half_hfg_gives_tsat_quality_half_and_harmonic_rho() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let p = 101325.0;
        let hf = fluid.h_sat_liquid(p).unwrap();
        let hg = fluid.h_sat_vapor(p).unwrap();
        let h = hf + 0.5 * (hg - hf);

        let state = fluid.state_ph(p, h).unwrap();
        let t_sat = fluid.saturation_temperature(p).unwrap();

        assert_eq!(state.phase, FluidPhase::TwoPhase);
        assert!(close_to(state.t, t_sat, 2)); // ±0.01 K
        assert!(close_to(state.quality.unwrap(), 0.5, 3)); // ±0.005

        // Harmonic mixture density
        let rhof = fluid.rho_sat_liquid(p).unwrap();
        let rhog = fluid.rho_sat_vapor(p).unwrap();
        let rho_mix = 1.0 / (0.5 / rhog + 0.5 / rhof);
        assert!((state.rho - rho_mix).abs() / rho_mix < 0.005);
    }

    #[test]
    fn n2_quality_spot_checks_0_25_and_0_75() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let p = 101325.0;
        let hf = fluid.h_sat_liquid(p).unwrap();
        let hg = fluid.h_sat_vapor(p).unwrap();
        let hfg = hg - hf;
        for x in [0.25, 0.75] {
            let state = fluid.state_ph(p, hf + x * hfg).unwrap();
            assert_eq!(state.phase, FluidPhase::TwoPhase);
            assert!(close_to(state.quality.unwrap(), x, 3));
            let rhof = fluid.rho_sat_liquid(p).unwrap();
            let rhog = fluid.rho_sat_vapor(p).unwrap();
            let rho_mix = 1.0 / (x / rhog + (1.0 - x) / rhof);
            assert!((state.rho - rho_mix).abs() / rho_mix < 0.005);
        }
    }

    #[test]
    fn n2_slightly_below_hf_is_liquid_above_hg_is_vapor() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let p = 101325.0;
        let hf = fluid.h_sat_liquid(p).unwrap();
        let hg = fluid.h_sat_vapor(p).unwrap();
        let delta = 1000.0; // 1 kJ/kg buffer

        let liquid = fluid.state_ph(p, hf - delta).unwrap();
        assert_eq!(liquid.phase, FluidPhase::Liquid);
        assert_eq!(liquid.quality, None);

        let vapor = fluid.state_ph(p, hg + delta).unwrap();
        assert_eq!(vapor.phase, FluidPhase::Vapor);
        assert_eq!(vapor.quality, None);
    }
}

mod round_trip_consistency {
    use super::*;

    fn roundtrip(name: &str, p: f64, t_liquid: f64, t_vapor: f64) {
        let fluid = RealFluid::new(name).unwrap();
        let hf = fluid.h_sat_liquid(p).unwrap();
        let hg = fluid.h_sat_vapor(p).unwrap();
        let h_values = [
            fluid.enthalpy_pt(p, t_liquid).unwrap(), // subcooled liquid
            hf + 0.3 * (hg - hf),                    // inside dome
            hf + 0.7 * (hg - hf),                    // inside dome
            fluid.enthalpy_pt(p, t_vapor).unwrap(),  // superheated vapor
        ];
        for h in h_values {
            let state = fluid.state_ph(p, h).unwrap();
            let h_back = match (state.phase, state.quality) {
                (FluidPhase::TwoPhase, Some(q)) => fluid.enthalpy_pq(p, q).unwrap(),
                _ => fluid.enthalpy_pt(p, state.t).unwrap(),
            };
            let rel = (h_back - h).abs() / h.abs().max(1.0);
            assert!(rel < 1e-6, "{name}: h={h} back={h_back}");
        }
    }

    #[test]
    fn nitrogen_h_state_ph_enthalpy_round_trip_below_1e_6_across_liquid_dome_vapor() {
        roundtrip("Nitrogen", 101325.0, 70.0, 100.0);
    }

    #[test]
    fn water_h_state_ph_enthalpy_round_trip_below_1e_6_across_liquid_dome_vapor() {
        roundtrip("Water", 101325.0, 350.0, 400.0);
    }

    #[test]
    fn hydrogen_h_state_ph_enthalpy_round_trip_below_1e_6_across_liquid_dome_vapor() {
        roundtrip("Hydrogen", 516.8e3, 25.0, 30.0);
    }

    #[test]
    fn supercritical_p_line_n2_at_5_mpa_100_k_phase_flag_correct_no_failure() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let p = 5e6; // well above Pcrit≈3.39 MPa
        let t = 100.0;
        let h = fluid.enthalpy_pt(p, t).unwrap();
        let state = fluid.state_ph(p, h).unwrap();
        assert_eq!(state.phase, FluidPhase::Supercritical);
        assert_eq!(state.quality, None);
        assert!(close_to(state.t, t, 2));
    }
}

mod internal_energy_ph_enthalpy_from_internal_energy_round_trip {
    use super::*;

    fn check(name: &str, p: f64) {
        let fluid = RealFluid::new(name).unwrap();
        let hf = fluid.h_sat_liquid(p).unwrap();
        let hg = fluid.h_sat_vapor(p).unwrap();
        let h_values = [
            hf - 5000.0,          // subcooled liquid
            hf + 0.4 * (hg - hf), // inside dome
            hg + 5000.0,          // superheated vapor
        ];
        for h in h_values {
            let u = fluid.internal_energy_ph(p, h).unwrap();
            let h_back = fluid.enthalpy_from_internal_energy(p, u).unwrap();
            let u_back = fluid.internal_energy_ph(p, h_back).unwrap();
            let rel_h = (h_back - h).abs() / h.abs().max(1.0);
            let rel_u = (u_back - u).abs() / u.abs().max(1.0);
            assert!(rel_h < 1e-8, "{name}: h {h} → {h_back}");
            assert!(rel_u < 1e-8, "{name}: u {u} → {u_back}");
        }
    }

    #[test]
    fn nitrogen_at_101_kpa_u_h_u_round_trip_below_1e_8_in_dome_and_single_phase() {
        check("Nitrogen", 101325.0);
    }

    #[test]
    fn water_at_101_kpa_u_h_u_round_trip_below_1e_8_in_dome_and_single_phase() {
        check("Water", 101325.0);
    }

    #[test]
    fn hydrogen_at_517_kpa_u_h_u_round_trip_below_1e_8_in_dome_and_single_phase() {
        check("Hydrogen", 516.8e3);
    }
}

#[test]
fn mc_adams_viscosity_n2_at_101_325_kpa_is_continuous_across_dome_boundaries_and_monotone_in_x() {
    let fluid = RealFluid::new("Nitrogen").unwrap();
    let p = 101325.0;
    let hf = fluid.h_sat_liquid(p).unwrap();
    let hg = fluid.h_sat_vapor(p).unwrap();
    let mut state = HeosState::by_name("Nitrogen").unwrap();

    state.update(InputPair::PQ, p, 0.0).unwrap();
    let muf = state.viscosity().unwrap();
    state.update(InputPair::PQ, p, 1.0).unwrap();
    let mug = state.viscosity().unwrap();

    // Slightly below dome → liquid viscosity ≈ muf (use tiny delta so T≈Tsat)
    let delta = 10.0; // 10 J/kg ≈ 0.01 K for liquid N2
    let state_l = fluid.state_ph(p, hf - delta).unwrap();
    assert!((state_l.mu - muf).abs() / muf < 0.01); // ±1%

    // Slightly above dome → vapor viscosity ≈ mug
    let state_v = fluid.state_ph(p, hg + delta).unwrap();
    assert!((state_v.mu - mug).abs() / mug < 0.01); // ±1%

    // Inside dome: monotonic in quality, decreasing (vapor has lower viscosity)
    let mus: Vec<f64> = [0.05, 0.25, 0.5, 0.75, 0.95]
        .iter()
        .map(|x| fluid.state_ph(p, hf + x * (hg - hf)).unwrap().mu)
        .collect();
    for w in mus.windows(2) {
        assert!(w[1] <= w[0], "{mus:?}");
    }
}

mod clamping_and_error_handling {
    use super::*;

    #[test]
    fn negative_pressure_input_gives_a_descriptive_error() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        let msg = fluid.state_ph(-1.0, 1e5).unwrap_err().to_string();
        assert!(msg.contains("Pressure must be positive"), "{msg}");
        assert!(msg.contains("Nitrogen"), "{msg}");
        let msg = fluid
            .saturation_temperature(-100.0)
            .unwrap_err()
            .to_string();
        assert!(msg.contains("Pressure must be positive"), "{msg}");
    }

    #[test]
    fn h_beyond_safe_bounds_gives_a_descriptive_error_naming_fluid_and_values() {
        let fluid = RealFluid::new("Nitrogen").unwrap();
        // Extreme h values should either work or fail with a descriptive error
        let msg = fluid.state_ph(101325.0, 1e15).unwrap_err().to_string();
        assert!(msg.contains("Nitrogen"), "{msg}");
        assert!(msg.contains("1000000000000000.00 J/kg"), "{msg}");
    }
}

#[test]
fn state_ph_performance_uncached_stays_in_the_flash_latency_band_and_repeats_are_far_cheaper() {
    let fluid = RealFluid::new("Nitrogen").unwrap();
    let p = 101325.0;
    let hf = fluid.h_sat_liquid(p).unwrap();
    let hg = fluid.h_sat_vapor(p).unwrap();

    // Warm-up (saturation caches).
    for _ in 0..10 {
        fluid.state_ph(p, hf + 0.5 * (hg - hf)).unwrap();
    }
    fluid.state_ph(p, hf - 5e3).unwrap();

    // Uncached SINGLE-PHASE path: a distinct exact h each call (subcooled
    // liquid, offsets ≪ the 5 kJ/kg subcooling) so every call misses the
    // (P, h) value cache AND pays a real HmassP flash.  (In-dome misses no
    // longer flash at all once satProps is cached, so they are useless as a
    // flash-latency probe.)
    // Latency probes under a parallel test runner see scheduler preemption as
    // noise; taking the best of a few batches filters it without loosening the
    // bound: a genuine regression — say a fresh state per call — costs
    // milliseconds on EVERY batch and still trips it.
    let runs = 500;
    let batches = 3;
    let mut miss_us = f64::INFINITY;
    for b in 0..batches {
        let t0 = Instant::now();
        for i in 0..runs {
            // Distinct h per call across batches too, so nothing hits the cache.
            fluid
                .state_ph(p, hf - 5e3 - ((b * runs + i) as f64) * 1e-3)
                .unwrap();
        }
        miss_us = f64::min(miss_us, t0.elapsed().as_secs_f64() * 1e6 / runs as f64);
    }
    println!("state_ph miss latency: {miss_us:.2} µs (best of {batches}×{runs})");
    assert!(miss_us < 500.0); // generous upper bound for CI

    // Cached path: repeated exact key rides the bounded cache.
    let h_repeat = hf + 0.25 * (hg - hf);
    fluid.state_ph(p, h_repeat).unwrap(); // populate
    let t2 = Instant::now();
    for _ in 0..runs {
        fluid.state_ph(p, h_repeat).unwrap();
    }
    let hit_us = t2.elapsed().as_secs_f64() * 1e6 / runs as f64;
    println!("state_ph hit latency: {hit_us:.2} µs ({runs} runs)");
    assert!(hit_us < miss_us); // hits must undercut recomputes
    assert!(hit_us < 50.0); // and stay near-free in absolute terms
}
