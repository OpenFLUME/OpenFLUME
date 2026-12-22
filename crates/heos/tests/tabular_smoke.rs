//! Fast tier: the tabular backend on a handful of Nitrogen states (plus one
//! fluid without transport models).  The full statistics over the key
//! fluids are in `tabular_accuracy.rs` (scientific tier); this suite checks
//! the contract on states a solve typically visits, building only the few
//! tiles they touch.

use openflume_heos::{
    FallbackReason, Fluid, HeosError, HeosState, InputPair, Param, Phase, TabularConfig,
    TabularFluid, TabularState,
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
    let t2 = tables("OrthoHydrogen");
    let mut s = TabularState::new(t2);
    let mut h = HeosState::by_name("OrthoHydrogen").unwrap();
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

/// Mirror of core's `EosSource` / `EosState`
/// (`crates/core/src/fluids/real_fluid/eos_state.rs`), minus the
/// core-only `BACKEND` constant.  The impls below forward to inherent
/// methods by name, so they compile only if `TabularFluid` / `TabularState`
/// have exactly `Fluid`'s / `HeosState`'s method set and signatures — what
/// core needs to implement its traits one-to-one.
// Only the method set matters (the impls type-check it); not every method
// is exercised.
#[allow(dead_code)]
trait Source: Send + Sync + std::fmt::Debug + 'static {
    fn load(name: &str) -> Result<Arc<Self>, HeosError>;
    fn p_critical(&self) -> f64;
    fn t_critical(&self) -> f64;
    fn t_min(&self) -> f64;
    fn t_max(&self) -> f64;
    fn t_triple(&self) -> f64;
    fn melting_temperature(&self, p: f64) -> Option<Result<f64, HeosError>>;
}

#[allow(dead_code)]
trait State: Send + 'static {
    type Src: Source;
    fn new(source: Arc<Self::Src>) -> Self;
    fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), HeosError>;
    fn t(&self) -> f64;
    fn p(&self) -> f64;
    fn q(&self) -> f64;
    fn phase(&self) -> Phase;
    fn rhomass(&self) -> f64;
    fn hmass(&mut self) -> Result<f64, HeosError>;
    fn umass(&mut self) -> Result<f64, HeosError>;
    fn smass(&mut self) -> Result<f64, HeosError>;
    fn cpmass(&mut self) -> Result<f64, HeosError>;
    fn cvmass(&mut self) -> Result<f64, HeosError>;
    fn speed_sound(&mut self) -> Result<f64, HeosError>;
    fn viscosity(&mut self) -> Result<f64, HeosError>;
    fn conductivity(&mut self) -> Result<f64, HeosError>;
    fn surface_tension(&mut self) -> Result<f64, HeosError>;
    fn first_partial_deriv(&mut self, of: Param, wrt: Param, c: Param) -> Result<f64, HeosError>;
    fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64, HeosError>;
}

macro_rules! mirror {
    ($src:ty, $st:ty, $load:expr, $melt:expr) => {
        impl Source for $src {
            fn load(name: &str) -> Result<Arc<Self>, HeosError> {
                $load(name)
            }
            fn p_critical(&self) -> f64 {
                <$src>::p_critical(self)
            }
            fn t_critical(&self) -> f64 {
                <$src>::t_critical(self)
            }
            fn t_min(&self) -> f64 {
                <$src>::t_min(self)
            }
            fn t_max(&self) -> f64 {
                <$src>::t_max(self)
            }
            fn t_triple(&self) -> f64 {
                <$src>::t_triple(self)
            }
            fn melting_temperature(&self, p: f64) -> Option<Result<f64, HeosError>> {
                $melt(self, p)
            }
        }
        impl State for $st {
            type Src = $src;
            fn new(source: Arc<$src>) -> Self {
                <$st>::new(source)
            }
            fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<(), HeosError> {
                <$st>::update(self, pair, v1, v2)
            }
            fn t(&self) -> f64 {
                <$st>::t(self)
            }
            fn p(&self) -> f64 {
                <$st>::p(self)
            }
            fn q(&self) -> f64 {
                <$st>::q(self)
            }
            fn phase(&self) -> Phase {
                <$st>::phase(self)
            }
            fn rhomass(&self) -> f64 {
                <$st>::rhomass(self)
            }
            fn hmass(&mut self) -> Result<f64, HeosError> {
                <$st>::hmass(self)
            }
            fn umass(&mut self) -> Result<f64, HeosError> {
                <$st>::umass(self)
            }
            fn smass(&mut self) -> Result<f64, HeosError> {
                <$st>::smass(self)
            }
            fn cpmass(&mut self) -> Result<f64, HeosError> {
                <$st>::cpmass(self)
            }
            fn cvmass(&mut self) -> Result<f64, HeosError> {
                <$st>::cvmass(self)
            }
            fn speed_sound(&mut self) -> Result<f64, HeosError> {
                <$st>::speed_sound(self)
            }
            fn viscosity(&mut self) -> Result<f64, HeosError> {
                <$st>::viscosity(self)
            }
            fn conductivity(&mut self) -> Result<f64, HeosError> {
                <$st>::conductivity(self)
            }
            fn surface_tension(&mut self) -> Result<f64, HeosError> {
                <$st>::surface_tension(self)
            }
            fn first_partial_deriv(
                &mut self,
                of: Param,
                wrt: Param,
                c: Param,
            ) -> Result<f64, HeosError> {
                <$st>::first_partial_deriv(self, of, wrt, c)
            }
            fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64, HeosError> {
                <$st>::first_saturation_deriv(self, of, wrt)
            }
        }
    };
}

mirror!(Fluid, HeosState, Fluid::by_name, |f: &Fluid, p| f
    .melting_line()
    .map(|m| m.t_of_p(p)));
mirror!(
    TabularFluid,
    TabularState,
    TabularFluid::by_name,
    TabularFluid::melting_temperature
);

/// One generic flash-and-read, as core's `EosFluid<S>` does it.
fn read<S: State>(name: &str, pair: InputPair, a: f64, b: f64) -> (f64, f64, f64, f64, Phase) {
    let src = S::Src::load(name).unwrap();
    assert!(
        src.p_critical() > 0.0 && src.t_critical() > src.t_triple() && src.t_max() > src.t_min()
    );
    assert!(src.melting_temperature(1e9).is_some());
    let mut s = S::new(src);
    s.update(pair, a, b).unwrap();
    (
        s.t(),
        s.rhomass(),
        s.hmass().unwrap(),
        s.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)
            .unwrap(),
        s.phase(),
    )
}

/// `TabularState` / `TabularFluid` plug into a generic EOS adapter exactly
/// like `HeosState` / `Fluid`, and agree with them to the backend's
/// accuracy (values 1e-6; the ρ partial 1e-4 of p/ρ, see
/// `tabular_accuracy.rs`).
#[test]
fn tabular_types_have_the_eos_state_surface() {
    for (pair, a, b) in [
        (InputPair::HmassP, 1.0e5, 1.0e6),
        (InputPair::PT, 1.0e6, 300.0),
    ] {
        let h = read::<HeosState>("Nitrogen", pair, a, b);
        let t = read::<TabularState>("Nitrogen", pair, a, b);
        assert_eq!(h.4, t.4);
        assert!(rel(t.0, h.0) <= 1e-6 && rel(t.1, h.1) <= 1e-6);
        assert!((t.2 - h.2).abs() <= 1e-6 * h.2.abs().max(1e4));
        assert!(((t.3 - h.3) * 1.0e6 / h.1).abs() <= 1e-4);
    }
    let f = TabularFluid::by_name("Water").unwrap();
    assert_eq!(
        f.melting_temperature(1e8).map(|r| r.unwrap()),
        Fluid::by_name("Water")
            .unwrap()
            .melting_line()
            .map(|m| m.t_of_p(1e8).unwrap())
    );
}
