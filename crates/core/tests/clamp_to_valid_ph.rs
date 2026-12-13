//! Port of `clampToValidPH.test.ts` — the compressed-liquid enthalpy floor.
//!
//! The global hmin is the saturated liquid at Tmin (the triple point), which
//! lies BELOW the lowest liquid enthalpy at every higher pressure (the
//! compressed liquid at the melting temperature holds more).  An iterate
//! clamped there made CoolProp's P-h flash throw, and a few hundred such
//! failures aborted the WASM module (refined subcooled chilldown solves).
//!
//! The clamp algorithm itself lives in `fluids::clamp` and is exercised
//! against a toy EOS probe by its unit tests (monotone floor ≥ hmin,
//! in-range states untouched, NaN propagation).  The cases below need real
//! fluids from the `openflume-heos` adapter.

#[test]
#[ignore = "pending: heos adapter (RealFluid)"]
fn nitrogen_para_hydrogen_water_floor_never_decreases_with_pressure_and_sits_at_or_above_hmin() {
    unimplemented!("clampToValidPH › per fluid: P ∈ {{1.1,1.5,2,3,5,8,20,50}} bar, h = hmin − 1e6");
}

#[test]
#[ignore = "pending: heos adapter (RealFluid)"]
fn leaves_in_range_states_untouched_liquid_dome_vapor() {
    unimplemented!(
        "clampToValidPH › Nitrogen (1e5,77.5),(4e5,80),(4e5,150),(10e5,300) and dome mid-point"
    );
}

#[test]
#[ignore = "pending: heos adapter (RealFluid)"]
fn a_clamped_overshoot_flashes_without_throwing_across_pressures() {
    unimplemented!(
        "clampToValidPH › Nitrogen/ParaHydrogen: 400 distinct pressures, statePH(clamped) never fails, phase liquid"
    );
}
