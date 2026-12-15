//! `RealFluid: Send + Sync` design contracts (no TypeScript counterpart —
//! the TypeScript is single-threaded):
//!
//! * the pooled-state design is history-free: a state that has been flashed
//!   through an arbitrary sequence of PT/PQ/HmassP updates (including failed
//!   ones) answers the next flash bit-for-bit like a brand-new state, so the
//!   results never depend on which pooled state served a call or on what ran
//!   before;
//! * concurrent callers on ONE instance get exactly the single-threaded
//!   results (the caches only ever hold values that a recompute reproduces
//!   bit-identically);
//! * the opt-in perf counters are per thread: a profiled thread sees its own
//!   calls only.

use openflume_core::math::DetMath;
use std::sync::Arc;
use std::thread;

use openflume_core::fluids::{FluidModel, FluidModelExt, PHDerivatives, PHState, RealFluid};
use openflume_core::perf::{get_perf_snapshot, set_perf_enabled};
use openflume_heos::{HeosState, InputPair};

/// Deterministic pseudo-random sequence in [0, 1).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

#[test]
fn a_reused_heos_state_flashes_bit_identically_to_a_fresh_one() {
    for name in ["Nitrogen", "Water", "NitrousOxide", "ParaHydrogen"] {
        let mut reused = HeosState::by_name(name).unwrap();
        let probe = RealFluid::new(name).unwrap();
        let (pc, tc) = (probe.critical_pressure(), probe.critical_temperature());
        let l = probe.limits().unwrap();
        let mut rng = Lcg(0x9E37_79B9_7F4A_7C15);
        let mut compared = 0;
        for i in 0..4000 {
            let p = (l.pmin * 1.5)
                * (pc / (l.pmin * 1.5)).dpowf(rng.next())
                * (1.0 + 0.5 * (i % 3) as f64 / 3.0);
            let t = l.tmin * 1.05 + (tc * 2.5 - l.tmin * 1.05) * rng.next();
            let (pair, a, b) = match i % 4 {
                0 => (InputPair::PT, p, t),
                1 => (InputPair::PQ, p.min(0.999 * pc), rng.next()),
                2 => (
                    InputPair::HmassP,
                    l.hmin + (l.hmax - l.hmin) * rng.next() * 0.2,
                    p,
                ),
                _ => (
                    InputPair::PUmass,
                    p,
                    l.hmin + (l.hmax - l.hmin) * rng.next() * 0.2,
                ),
            };
            let mut fresh = HeosState::by_name(name).unwrap();
            let r_fresh = fresh.update(pair, a, b);
            let r_reused = reused.update(pair, a, b);
            assert_eq!(r_fresh.is_ok(), r_reused.is_ok(), "{name} #{i} {pair:?}");
            if r_fresh.is_ok() {
                compared += 1;
                assert_eq!(fresh.t().to_bits(), reused.t().to_bits(), "{name} #{i} T");
                assert_eq!(
                    fresh.rhomass().to_bits(),
                    reused.rhomass().to_bits(),
                    "{name} #{i} rho"
                );
                assert_eq!(fresh.q().to_bits(), reused.q().to_bits(), "{name} #{i} q");
                assert_eq!(fresh.phase(), reused.phase(), "{name} #{i} phase");
                assert_eq!(
                    fresh.hmass().unwrap().to_bits(),
                    reused.hmass().unwrap().to_bits(),
                    "{name} #{i} h"
                );
            }
        }
        assert!(compared > 1500, "{name}: only {compared} flashes succeeded");
    }
}

type Row = (PHState, PHDerivatives, f64);

fn workload(f: &RealFluid, k: usize) -> Vec<Row> {
    let (p0, p1) = (1.0e6, 2.5e6);
    let sat = f.saturation(p0).unwrap();
    let mut out = Vec::new();
    for i in 0..300 {
        let p = p0 + (p1 - p0) * ((i * 7 + k) % 100) as f64 / 100.0;
        let s = f.saturation(p).unwrap();
        let h = match i % 4 {
            0 => s.hf - 5e3 - 10.0 * i as f64,
            1 => s.hf + 0.3 * (s.hg - s.hf),
            2 => s.hg + 5e3 + 10.0 * i as f64,
            _ => sat.hg + 3e5 + 100.0 * i as f64,
        };
        let st = f.state_ph(p, h).unwrap();
        let d = f.derivatives_ph(p, h).unwrap();
        let u = f.internal_energy_ph(p, h).unwrap();
        out.push((st, d, u));
    }
    out
}

#[test]
fn concurrent_callers_on_one_instance_get_the_single_threaded_results() {
    let reference = workload(&RealFluid::new("Nitrogen").unwrap(), 0);
    let shared = Arc::new(RealFluid::new("Nitrogen").unwrap());
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let f = shared.clone();
            thread::spawn(move || workload(&f, 0))
        })
        .collect();
    for h in handles {
        let got = h.join().unwrap();
        assert_eq!(got.len(), reference.len());
        for (g, w) in got.iter().zip(&reference) {
            assert_eq!(g.0, w.0);
            assert_eq!(g.1, w.1);
            assert_eq!(g.2.to_bits(), w.2.to_bits());
        }
    }
    // Pool and caches stayed bounded and usable.
    let sizes = shared.cache_sizes();
    assert!(sizes.state_pool >= 1 && sizes.state_pool <= 32);
}

#[test]
fn the_perf_counters_are_per_thread() {
    let f = Arc::new(RealFluid::new("Nitrogen").unwrap());
    set_perf_enabled(true);
    let h = f.enthalpy_pt(1e6, 90.0).unwrap();
    f.state_ph(1e6, h).unwrap();
    // Another thread works on the same instance without touching our counters.
    let f2 = f.clone();
    thread::spawn(move || {
        for i in 0..50 {
            f2.state_ph(1e6, h + i as f64).unwrap();
        }
    })
    .join()
    .unwrap();
    let snap = get_perf_snapshot();
    set_perf_enabled(false);
    assert_eq!(snap.property_calls.state_ph, 1);
}

/// HEOS finding (docs/dev/tabular-backend.md, "Findings"): an Air HmassP
/// flash at p_c < p < p_sat,max fails and leaves the state's imposed phase
/// set, so every later PT update on the SAME `HeosState` fails ("p is not a
/// valid number").  The raw `HeosState` still behaves that way (asserted
/// first, so the test notices when HEOS itself is fixed); core's `EosState`
/// impl replaces the state after any failed update, so neither a reused
/// state nor a pooled `RealFluid` carries the failure into the next call.
#[test]
fn failed_update_does_not_poison_pooled_state() {
    use openflume_core::fluids::EosState;
    let (p_bad, h_bad) = (3.7878e6, 86.8e3);
    let (p, t) = (1.0e5, 300.0);

    let mut raw = HeosState::by_name("Air").unwrap();
    assert!(raw.update(InputPair::HmassP, h_bad, p_bad).is_err());
    assert!(
        raw.update(InputPair::PT, p, t).is_err(),
        "raw HeosState no longer poisoned: drop the reset in core's EosState impl?"
    );

    let mut fresh = HeosState::by_name("Air").unwrap();
    fresh.update(InputPair::PT, p, t).unwrap();
    let mut reused = HeosState::by_name("Air").unwrap();
    assert!(EosState::update(&mut reused, InputPair::HmassP, h_bad, p_bad).is_err());
    EosState::update(&mut reused, InputPair::PT, p, t).unwrap();
    assert_eq!(reused.rhomass().to_bits(), fresh.rhomass().to_bits());
    assert_eq!(
        reused.hmass().unwrap().to_bits(),
        fresh.hmass().unwrap().to_bits()
    );

    // Through the adapter: the failed (P, h) evaluation (whatever its
    // fallback chain returns) leaves the pool usable.
    let reference = RealFluid::new("Air").unwrap().state_pt(p, t).unwrap();
    let air = RealFluid::new("Air").unwrap();
    let _ = air.state_ph(p_bad, h_bad);
    let _ = air.internal_energy_ph(p_bad, h_bad);
    assert_eq!(air.state_pt(p, t).unwrap(), reference);
}
