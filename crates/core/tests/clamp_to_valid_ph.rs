//! Port of `clampToValidPH.test.ts` — the compressed-liquid enthalpy floor.
//!
//! The global hmin is the saturated liquid at Tmin (the triple point), which
//! lies BELOW the lowest liquid enthalpy at every higher pressure (the
//! compressed liquid at the melting temperature holds more).  An iterate
//! clamped there made CoolProp's P-h flash throw, and a few hundred such
//! failures aborted the WASM module (refined subcooled chilldown solves).
//!
//! The clamp algorithm itself lives in `fluids::clamp` and is also exercised
//! against a toy EOS probe by its unit tests; the cases below run it against
//! the real fluids through the `openflume-heos` adapter.

use openflume_core::fluids::{FluidModel, FluidModelExt, FluidPhase, RealFluid};

fn floor_never_decreases(name: &str) {
    let f = RealFluid::new(name).unwrap();
    let l = f.limits().unwrap();
    let mut prev = f64::NEG_INFINITY;
    for bar in [1.1, 1.5, 2.0, 3.0, 5.0, 8.0, 20.0, 50.0] {
        let p = bar * 1e5;
        let (cp, h) = f.clamp_to_valid_ph(p, l.hmin - 1e6);
        assert_eq!(cp, p);
        assert!(h >= l.hmin, "{name} P={p}: {h} < hmin {}", l.hmin);
        assert!(h >= prev - 1e-6, "{name} P={p}: floor decreased");
        prev = h;
    }
    assert!(prev > l.hmin);
}

#[test]
fn nitrogen_the_floor_never_decreases_with_pressure_and_sits_at_or_above_hmin() {
    floor_never_decreases("Nitrogen");
}

#[test]
fn para_hydrogen_the_floor_never_decreases_with_pressure_and_sits_at_or_above_hmin() {
    floor_never_decreases("ParaHydrogen");
}

#[test]
fn water_the_floor_never_decreases_with_pressure_and_sits_at_or_above_hmin() {
    floor_never_decreases("Water");
}

#[test]
fn leaves_in_range_states_untouched_liquid_dome_vapor() {
    let f = RealFluid::new("Nitrogen").unwrap();
    for (p, t) in [(1e5, 77.5), (4e5, 80.0), (4e5, 150.0), (10e5, 300.0)] {
        let h = f.enthalpy_pt(p, t).unwrap();
        assert_eq!(f.clamp_to_valid_ph(p, h), (p, h), "P={p} T={t}");
    }
    let sat = f.saturation(5e5).unwrap();
    let h_mid = 0.5 * (sat.hf + sat.hg);
    assert_eq!(f.clamp_to_valid_ph(5e5, h_mid), (5e5, h_mid));
}

fn clamped_overshoot_flashes(name: &str, bar0: f64, dbar: f64) {
    let f = RealFluid::new(name).unwrap();
    let l = f.limits().unwrap();
    let mut failures = 0;
    for i in 0..400usize {
        let p = (bar0 + dbar * i as f64) * 1e5 * 1.0003; // distinct cache keys
        let (cp, ch) = f.clamp_to_valid_ph(p, l.hmin - 1e4 * (i % 7) as f64);
        match f.state_ph(cp, ch) {
            Ok(s) => {
                assert!(s.t.is_finite());
                assert_eq!(s.phase, FluidPhase::Liquid, "{name} P={p}");
            }
            Err(_) => failures += 1,
        }
    }
    assert_eq!(failures, 0);
}

#[test]
fn nitrogen_a_clamped_overshoot_flashes_without_failing_across_pressures() {
    clamped_overshoot_flashes("Nitrogen", 1.0, 0.02);
}

#[test]
fn para_hydrogen_a_clamped_overshoot_flashes_without_failing_across_pressures() {
    clamped_overshoot_flashes("ParaHydrogen", 1.1, 0.01);
}

/// Beyond the three TypeScript fluids: every catalogue fluid's clamped
/// overshoot (`hmin − 1e6`) must flash at subcritical pressures (liquid, or
/// the dome edge for fluids whose floor rounds into it) — the failure class
/// the floor exists to prevent, including fluids with no melting line (their
/// one rejected melting query disables the probe, never the clamp).
#[test]
fn every_catalogue_fluids_clamped_overshoot_flashes() {
    use openflume_core::fluids::FLUID_CATALOGUE;
    let mut cases = 0;
    for e in FLUID_CATALOGUE.iter() {
        let f = RealFluid::new(e.name).unwrap();
        let l = f.limits().unwrap();
        for bar in [1.1, 2.0, 5.0, 20.0] {
            let p = bar * 1e5;
            if p >= f.critical_pressure() {
                continue;
            }
            cases += 1;
            let (cp, ch) = f.clamp_to_valid_ph(p, l.hmin - 1e6);
            let s = f
                .state_ph(cp, ch)
                .unwrap_or_else(|err| panic!("{} P={p}: {err}", e.name));
            assert!(
                matches!(s.phase, FluidPhase::Liquid | FluidPhase::TwoPhase),
                "{} P={p}: {:?}",
                e.name,
                s.phase
            );
        }
    }
    assert!(cases > 400, "{cases}");
}
