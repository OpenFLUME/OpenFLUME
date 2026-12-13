//! The opt-in `perf` counters fire at the same points as in the TypeScript
//! `RealFluid` (`beginProp`/`recordPHKey`/`recordCacheHit`): one entry per
//! public property call, nested saturation work counted under its own kind,
//! cache hits attributed to the entry point that was answered from the fused
//! (P, h) entry.  The counters are thread-local, so each test (its own thread)
//! sees only its own calls.

use openflume_core::fluids::{FluidModel, RealFluid, RealFluidApi};
use openflume_core::perf::{PerfSnapshot, get_perf_snapshot, set_perf_enabled};

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        set_perf_enabled(false);
    }
}

fn profiled(f: impl FnOnce()) -> PerfSnapshot {
    let _r = Reset;
    set_perf_enabled(true);
    f();
    get_perf_snapshot()
}

const P: f64 = 1.0e6;

fn n2() -> RealFluid {
    RealFluid::new("Nitrogen").unwrap()
}

#[test]
fn disabled_by_default_nothing_is_recorded() {
    let f = n2();
    f.state_ph(P, f.enthalpy_pt(P, 90.0).unwrap()).unwrap();
    assert_eq!(get_perf_snapshot().property_calls.state_ph, 0);
}

#[test]
fn state_ph_in_the_dome_counts_itself_and_the_saturation_solve_it_triggers() {
    let f = n2();
    let sat = f.saturation_properties(P).unwrap();
    let cold = n2(); // satProps not cached here
    let h = 0.5 * (sat.hf + sat.hg);
    let snap = profiled(|| {
        cold.state_ph(P, h).unwrap();
    });
    assert_eq!(snap.property_calls.state_ph, 1);
    assert_eq!(snap.property_calls.get_sat_props, 1);
    assert_eq!(snap.unique_state_ph, 1);
    assert_eq!(snap.cache_hits.state_ph, 0);
    assert!(snap.property_ms >= 0.0);
}

#[test]
fn a_repeat_is_a_cache_hit_and_the_fused_entry_serves_internal_energy_and_derivatives() {
    let f = n2();
    let h = f.enthalpy_pt(P, 90.0).unwrap(); // liquid
    let snap = profiled(|| {
        f.state_ph(P, h).unwrap(); // miss: flash, u and partials stored with it
        f.state_ph(P, h).unwrap(); // hit
        f.internal_energy_ph(P, h).unwrap(); // served from the fused entry
        f.derivatives_ph(P, h).unwrap(); // served from the fused entry
    });
    assert_eq!(snap.property_calls.state_ph, 2);
    assert_eq!(snap.cache_hits.state_ph, 1);
    assert_eq!(snap.property_calls.internal_energy_ph, 1);
    assert_eq!(snap.cache_hits.internal_energy_ph, 1);
    assert_eq!(snap.property_calls.derivatives_ph, 1);
    assert_eq!(snap.cache_hits.derivatives_ph, 1);
    assert_eq!(snap.unique_state_ph, 1, "distinct (fluid, P, h) keys");
    assert_eq!(snap.unique_internal_energy_ph, 1);
}

#[test]
fn two_phase_derivatives_count_the_saturation_bundle_and_slope_lookups() {
    let f = n2();
    let sat = f.saturation_properties(P).unwrap();
    let h = 0.5 * (sat.hf + sat.hg);
    // A fresh instance: the bundle (and, opportunistically, the slopes) are
    // computed by the first lookup; nothing is served from a cache.
    let cold = n2();
    let snap = profiled(|| {
        cold.derivatives_ph(P, h).unwrap();
    });
    assert_eq!(snap.property_calls.derivatives_ph, 1);
    assert_eq!(
        snap.property_calls.get_sat_props, 2,
        "region test + algebra"
    );
    assert_eq!(snap.property_calls.get_sat_derivs, 1);
}

#[test]
fn pt_path_properties_count_pt_flashes_and_reporting_counts_once() {
    let f = n2();
    let h = f.enthalpy_pt(P, 200.0).unwrap();
    let snap = profiled(|| {
        f.density(P, 200.0).unwrap();
        f.cp(P, 200.0).unwrap();
        f.transport_props_pt(P, 200.0).unwrap();
        f.reporting_properties_ph(P, h);
        // Rejected before any work: no property entry.
        f.reporting_properties_ph(-1.0, h);
    });
    assert_eq!(snap.property_calls.pt_flash, 3);
    assert_eq!(snap.property_calls.reporting_ph, 1);
}
