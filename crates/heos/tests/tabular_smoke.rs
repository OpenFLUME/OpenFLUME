//! Fast tier: the tabular backend on a handful of Nitrogen states (plus one
//! fluid without transport models).  The full statistics over the key
//! fluids are in `tabular_accuracy.rs` (scientific tier); this suite checks
//! the contract on states a solve typically visits, building only the few
//! tiles they touch.

use openflume_heos::{
    FallbackReason, Fluid, HeosError, HeosState, InputPair, Param, Phase, PropertyBackend,
    PropertyState, TabularConfig, TabularFluid, TabularState,
};
use std::sync::Arc;

fn tables(name: &str) -> Arc<TabularFluid> {
    Arc::new(TabularFluid::new(Fluid::by_name(name).unwrap(), TabularConfig::default()).unwrap())
}

fn rel(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

/// (p [Pa], T [K]) single-phase Nitrogen states: compressed liquid, liquid
/// near the bubble line, vapour near the dew line, warm gas, supercritical,
/// dilute vapour below the triple point.
const STATES: &[(f64, f64)] = &[
    (1.0e6, 80.0),
    (1.0e6, 103.5),
    (1.0e6, 104.5),
    (1.0e6, 300.0),
    (1.0e7, 150.0),
];

/// A dilute vapour state below Nitrogen's triple pressure (12.5 kPa).
/// HEOS's PT flash refuses those inputs, so it is set up by (ρ, T) and
/// queried by (p, h), as HEOS's own HmassP flash solves it.
fn subtriple_state() -> (f64, f64) {
    let mut h = HeosState::by_name("Nitrogen").unwrap();
    let t = 100.0;
    let rho = 5.0e3 * h.molar_mass() / (h.gas_constant() * t);
    h.update(InputPair::DmassT, rho, t).unwrap();
    (h.p(), h.hmass().unwrap())
}

/// Accuracy target of the backend (relative): 1e-6 for T, ρ, cp; 1e-5 for
/// μ and k (see `docs/dev/tabular-backend.md`).
#[test]
fn single_phase_ph_states_match_heos() {
    let tab = tables("Nitrogen");
    let mut cases: Vec<(f64, f64)> = STATES
        .iter()
        .map(|&(p, t)| {
            let mut h = HeosState::by_name("Nitrogen").unwrap();
            h.update(InputPair::PT, p, t).unwrap();
            (p, h.hmass().unwrap())
        })
        .collect();
    cases.push(subtriple_state());
    for (p, hm) in cases {
        let mut h = HeosState::by_name("Nitrogen").unwrap();
        h.update(InputPair::HmassP, hm, p).unwrap();
        let t = h.t();
        let mut s = TabularState::new(tab.clone());
        s.update(InputPair::HmassP, hm, p).unwrap();
        assert!(s.is_tabular(), "p={p} T={t}: {:?}", s.last_fallback());
        assert_eq!(s.phase(), h.phase(), "p={p} T={t}");
        assert!(rel(s.t(), h.t()) <= 1e-6, "T at p={p} T={t}");
        assert!(rel(s.rhomass(), h.rhomass()) <= 1e-6, "rho at p={p} T={t}");
        assert!(
            rel(s.cpmass().unwrap(), h.cpmass().unwrap()) <= 1e-6,
            "cp at p={p} T={t}"
        );
        assert!(
            rel(s.viscosity().unwrap(), h.viscosity().unwrap()) <= 1e-5,
            "mu at p={p} T={t}"
        );
        assert!(
            rel(s.conductivity().unwrap(), h.conductivity().unwrap()) <= 1e-5,
            "k at p={p} T={t}"
        );
        assert_eq!(s.q(), h.q(), "single-phase quality flag");
        // Not tabulated: evaluated by HEOS's EOS at the table's (T, ρ), so
        // within the same 1e-6 (s, cv, w are smooth in T, ρ).
        assert!(rel(s.smass().unwrap(), h.smass().unwrap()) <= 1e-6);
        assert!(rel(s.speed_sound().unwrap(), h.speed_sound().unwrap()) <= 1e-6);
    }
}

/// The returned partials are the derivatives of the interpolated values:
/// central differences of the interpolant with a step of 1e-7 (relative,
/// well inside a cell) agree to 1e-6 of the log-sensitivity scale
/// (∂X/∂p·p/X, ∂X/∂h·cp·T/X); the difference error is ~1e-8.
#[test]
fn partials_are_derivatives_of_the_interpolant() {
    let tab = tables("Nitrogen");
    for &(p, t) in STATES {
        let mut h = HeosState::by_name("Nitrogen").unwrap();
        h.update(InputPair::PT, p, t).unwrap();
        let hm = h.hmass().unwrap();
        let cpt = h.cpmass().unwrap() * t;
        let val = |pp: f64, hh: f64, of: Param| -> f64 {
            let mut s = TabularState::new(tab.clone());
            s.update(InputPair::HmassP, hh, pp).unwrap();
            match of {
                Param::T => s.t(),
                Param::Dmass => s.rhomass(),
                _ => s.cpmass().unwrap(),
            }
        };
        let mut s = TabularState::new(tab.clone());
        s.update(InputPair::HmassP, hm, p).unwrap();
        for of in [Param::T, Param::Dmass, Param::Cpmass] {
            let x = val(p, hm, of);
            let dp = 1e-7 * p;
            let dh = 1e-7 * cpt;
            let fd_p = (val(p + dp, hm, of) - val(p - dp, hm, of)) / (2.0 * dp);
            let fd_h = (val(p, hm + dh, of) - val(p, hm - dh, of)) / (2.0 * dh);
            let a_p = s.first_partial_deriv(of, Param::P, Param::Hmass).unwrap();
            let a_h = s.first_partial_deriv(of, Param::Hmass, Param::P).unwrap();
            assert!(
                ((a_p - fd_p) * p / x).abs() <= 1e-6,
                "d/dp of {of:?} at p={p} T={t}"
            );
            assert!(
                ((a_h - fd_h) * cpt / x).abs() <= 1e-6,
                "d/dh of {of:?} at p={p} T={t}"
            );
        }
        // u = h − p/ρ: its partials follow from ρ's.
        let rho = s.rhomass();
        let du_dh = 1.0
            + p / (rho * rho)
                * s.first_partial_deriv(Param::Dmass, Param::Hmass, Param::P)
                    .unwrap();
        assert_eq!(
            s.first_partial_deriv(Param::Umass, Param::Hmass, Param::P)
                .unwrap(),
            du_dh
        );
    }
}

/// Two-phase and saturation states are mixed from the saturation curve as
/// HEOS mixes its saturated states; the curve reproduces HEOS to ~1e-10
/// (Hermite in ln p on exact HEOS knots), asserted at 1e-8.
#[test]
fn saturation_and_two_phase_states_match_heos() {
    let tab = tables("Nitrogen");
    let p = 1.0e6;
    for q in [0.0, 0.3, 1.0] {
        let mut h = HeosState::by_name("Nitrogen").unwrap();
        let mut s = TabularState::new(tab.clone());
        h.update(InputPair::PQ, p, q).unwrap();
        s.update(InputPair::PQ, p, q).unwrap();
        assert!(s.is_tabular());
        assert_eq!(s.phase(), Phase::TwoPhase);
        assert!(rel(s.t(), h.t()) <= 1e-8);
        assert!(rel(s.rhomass(), h.rhomass()) <= 1e-8);
        assert!(rel(s.hmass().unwrap(), h.hmass().unwrap()) <= 1e-8);
        assert!(rel(s.smass().unwrap(), h.smass().unwrap()) <= 1e-8);
        if q == 0.0 || q == 1.0 {
            for of in [Param::T, Param::Hmass, Param::Dmass] {
                let a = s.first_saturation_deriv(of, Param::P).unwrap();
                let b = h.first_saturation_deriv(of, Param::P).unwrap();
                // Knot slopes are second-order differences (δ = 1e-5 in
                // ln p): ~1e-9 relative.
                assert!(rel(a, b) <= 1e-7, "d{of:?}/dp at q={q}");
            }
            assert!(rel(s.viscosity().unwrap(), h.viscosity().unwrap()) <= 1e-8);
        }
        // HmassP inside the dome.
        let hm = h.hmass().unwrap();
        if q == 0.3 {
            let mut s2 = TabularState::new(tab.clone());
            let mut h2 = HeosState::by_name("Nitrogen").unwrap();
            s2.update(InputPair::HmassP, hm, p).unwrap();
            h2.update(InputPair::HmassP, hm, p).unwrap();
            assert_eq!(s2.phase(), Phase::TwoPhase);
            assert!((s2.q() - h2.q()).abs() <= 1e-8);
            assert!(rel(s2.t(), h2.t()) <= 1e-8);
            assert!(s2.surface_tension().is_ok());
        }
    }
    // QT inverts the curve's T_sat(p).
    let mut h = HeosState::by_name("Nitrogen").unwrap();
    let mut s = TabularState::new(tab);
    h.update(InputPair::QT, 0.0, 90.0).unwrap();
    s.update(InputPair::QT, 0.0, 90.0).unwrap();
    assert!(s.is_tabular());
    assert!(rel(s.p(), h.p()) <= 1e-8);
}

/// PT and PU inputs are solved through the (p, h) table: the enthalpy
/// found matches HEOS to 1e-6 of cp·T (T and ρ errors ≤ 1e-6 imply it).
#[test]
fn pt_and_pu_inverses_match_heos() {
    let tab = tables("Nitrogen");
    for &(p, t) in STATES {
        let mut h = HeosState::by_name("Nitrogen").unwrap();
        h.update(InputPair::PT, p, t).unwrap();
        let (hm, um, cpt) = (
            h.hmass().unwrap(),
            h.umass().unwrap(),
            h.cpmass().unwrap() * t,
        );
        let mut s = TabularState::new(tab.clone());
        s.update(InputPair::PT, p, t).unwrap();
        assert!(s.is_tabular(), "PT p={p} T={t}");
        assert_eq!(s.t(), t);
        assert_eq!(s.phase(), h.phase());
        assert!((s.hmass().unwrap() - hm).abs() <= 1e-6 * cpt);
        s.update(InputPair::PUmass, p, um).unwrap();
        assert!(s.is_tabular(), "PU p={p} T={t}");
        assert!((s.hmass().unwrap() - hm).abs() <= 1e-6 * cpt);
        assert!(rel(s.t(), t) <= 1e-6);
    }
    // On the saturation curve HEOS decides (and rejects the input).
    let mut s = TabularState::new(tab.clone());
    let mut h = HeosState::by_name("Nitrogen").unwrap();
    h.update(InputPair::PQ, 1.0e6, 0.0).unwrap();
    let tsat = h.t();
    let r = s.update(InputPair::PT, 1.0e6, tsat);
    assert_eq!(s.last_fallback(), Some(FallbackReason::PhaseBoundary));
    assert_eq!(
        r.is_err(),
        HeosState::by_name("Nitrogen")
            .unwrap()
            .update(InputPair::PT, 1.0e6, tsat)
            .is_err()
    );
}

/// Near the critical point, outside the tables and for untabulated inputs
/// the state is HEOS's, bit for bit, and the fallback is counted.
#[test]
fn fallbacks_are_heos_and_counted() {
    let tab = tables("Nitrogen");
    let f = tab.fluid().clone();
    let (pc, tc) = (f.p_critical(), f.t_critical());
    let mut h = HeosState::new(f.clone());
    h.update(InputPair::PT, pc * 1.01, tc * 1.001).unwrap();
    let hc = h.hmass().unwrap();
    let cases: [(InputPair, f64, f64, FallbackReason); 4] = [
        (
            InputPair::HmassP,
            hc,
            pc * 1.01,
            FallbackReason::CriticalBand,
        ),
        (InputPair::PQ, 0.99 * pc, 0.5, FallbackReason::CriticalBand),
        (InputPair::HmassP, hc, 1e12, FallbackReason::OutOfRange),
        (
            InputPair::DmassT,
            100.0,
            300.0,
            FallbackReason::UnsupportedInput,
        ),
    ];
    let before = tab.stats().fallback_total();
    for (pair, a, b, why) in cases {
        let mut s = TabularState::new(tab.clone());
        let mut r = HeosState::new(f.clone());
        let rs = s.update(pair, a, b);
        let rr = r.update(pair, a, b);
        assert_eq!(s.last_fallback(), Some(why), "{pair:?}");
        assert_eq!(rs, rr);
        if rr.is_ok() {
            assert_eq!(s.t().to_bits(), r.t().to_bits());
            assert_eq!(s.rhomass().to_bits(), r.rhomass().to_bits());
            assert_eq!(s.hmass().unwrap().to_bits(), r.hmass().unwrap().to_bits());
        }
    }
    assert_eq!(tab.stats().fallback_total() - before, 4);
}

/// Invalid inputs give HEOS's errors.
#[test]
fn errors_are_heos_errors() {
    let tab = tables("Nitrogen");
    for (pair, a, b) in [
        (InputPair::PQ, 1.0e6, 1.5),
        (InputPair::HmassP, f64::NAN, 1.0e6),
        (InputPair::HmassP, 1.0e5, -1.0),
    ] {
        let mut s = TabularState::new(tab.clone());
        let mut h = HeosState::by_name("Nitrogen").unwrap();
        assert_eq!(s.update(pair, a, b), h.update(pair, a, b), "{pair:?}");
    }
    // A fluid without transport models: NoModel exactly as HEOS.
    let t2 = tables("NitrousOxide");
    let mut s = TabularState::new(t2);
    let mut h = HeosState::by_name("NitrousOxide").unwrap();
    s.update(InputPair::PT, 1.0e5, 300.0).unwrap();
    h.update(InputPair::PT, 1.0e5, 300.0).unwrap();
    assert!(s.is_tabular());
    assert!(matches!(s.viscosity(), Err(HeosError::NoModel(_))));
    assert_eq!(s.viscosity(), h.viscosity());
    assert_eq!(s.conductivity(), h.conductivity());
}

/// Results do not depend on which tiles were built first or on which
/// thread (each node is a pure function of its grid indices).
#[test]
fn results_are_independent_of_build_order() {
    let read = |tab: &Arc<TabularFluid>, order: &[usize]| -> Vec<(usize, [u64; 4])> {
        let mut out: Vec<(usize, [u64; 4])> = order
            .iter()
            .map(|&i| {
                let (p, t) = STATES[i];
                let mut s = TabularState::new(tab.clone());
                s.update(InputPair::PT, p, t).unwrap();
                (
                    i,
                    [
                        s.hmass().unwrap().to_bits(),
                        s.rhomass().to_bits(),
                        s.cpmass().unwrap().to_bits(),
                        s.first_partial_deriv(Param::T, Param::P, Param::Hmass)
                            .unwrap()
                            .to_bits(),
                    ],
                )
            })
            .collect();
        out.sort_by_key(|e| e.0);
        out
    };
    let fwd: Vec<usize> = (0..STATES.len()).collect();
    let rev: Vec<usize> = fwd.iter().rev().copied().collect();
    let a = read(&tables("Nitrogen"), &fwd);
    let t2 = tables("Nitrogen");
    let b = std::thread::spawn(move || read(&t2, &rev)).join().unwrap();
    assert_eq!(a, b);
}

/// The HEOS variant of `PropertyState` is `HeosState`, bit for bit.
#[test]
fn property_state_heos_is_heos_state() {
    let f = Fluid::by_name("Nitrogen").unwrap();
    let mut a = PropertyBackend::heos(f.clone()).new_state();
    let mut b = HeosState::new(f.clone());
    for (pair, x, y) in [
        (InputPair::HmassP, 1.0e5, 1.0e6),
        (InputPair::PT, 1.0e6, 300.0),
        (InputPair::PQ, 1.0e6, 0.4),
        (InputPair::QT, 1.0, 90.0),
        (InputPair::PUmass, 1.0e6, 5.0e4),
    ] {
        assert_eq!(a.update(pair, x, y), b.update(pair, x, y));
        assert_eq!(a.t().to_bits(), b.t().to_bits());
        assert_eq!(a.rhomass().to_bits(), b.rhomass().to_bits());
        assert_eq!(a.hmass().unwrap().to_bits(), b.hmass().unwrap().to_bits());
        assert_eq!(a.cpmass().unwrap().to_bits(), b.cpmass().unwrap().to_bits());
        assert_eq!(
            a.viscosity().map(f64::to_bits),
            b.viscosity().map(f64::to_bits)
        );
        assert_eq!(
            a.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)
                .map(f64::to_bits),
            b.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)
                .map(f64::to_bits)
        );
        assert_eq!(a.phase(), b.phase());
        assert_eq!(a.q().to_bits(), b.q().to_bits());
    }
    let t = PropertyBackend::Tabular(tables("Nitrogen"));
    assert!(matches!(t.new_state(), PropertyState::Tabular(_)));
    assert_eq!(t.fluid().name(), "Nitrogen");
}
