//! `solver::safe_props` — the real-fluid failure-recovery cascade
//! (`safeStatePH`, `safeInternalEnergyPH`, `clampToValidPHFor`).
//!
//! The TypeScript has no direct test file for it (it is exercised through the
//! solver; `propertyFallbackCertification.test.ts` mocks it).  The cascade is
//! driven here through a `FaultyFluid` wrapper that delegates to a real
//! `RealFluid` and fails selected calls, so every tier fires on a real EOS:
//!
//! 1. `fresh_factory`  — `state_ph` fails with an abort-class message;
//! 2. `props_si`       — `state_ph` fails, the direct property calls work;
//! 3. `saturation_dome`— the direct calls fail too, the state is in the dome;
//! 4. `last_resort`    — nothing works.

use std::any::Any;

use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
use openflume_core::fluids::{
    FluidCapabilities, FluidError, FluidLimits, FluidModel, FluidPhase, FluidResult, IdealGas,
    PHState, PropsSiOutput, RealFluid, RealFluidApi, ReportingPropertiesPH, SatProps,
    TransportProps,
};
use openflume_core::solver::safe_props::{
    clamp_to_valid_ph_for, safe_internal_energy_ph, safe_state_ph,
};

/// A real fluid whose `state_ph` / `internal_energy_ph` fail on demand, whose
/// direct property calls can be disabled, and whose saturation bundle can be
/// made to fail.
#[derive(Debug)]
struct FaultyFluid {
    inner: RealFluid,
    state_ph_error: Option<&'static str>,
    internal_energy_error: Option<&'static str>,
    direct_calls_work: bool,
    saturation_works: bool,
}

impl FaultyFluid {
    fn new(state_ph_error: Option<&'static str>) -> Self {
        Self {
            inner: RealFluid::new("Nitrogen").unwrap(),
            state_ph_error,
            internal_energy_error: None,
            direct_calls_work: true,
            saturation_works: true,
        }
    }
}

impl FluidModel for FaultyFluid {
    fn capabilities(&self) -> FluidCapabilities {
        self.inner.capabilities()
    }
    fn density(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.density(p, t)
    }
    fn viscosity(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.viscosity(p, t)
    }
    fn cp(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.cp(p, t)
    }
    fn cv(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.cv(p, t)
    }
    fn enthalpy(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.enthalpy(p, t)
    }
    fn internal_energy(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.internal_energy(p, t)
    }
    fn temperature_from_enthalpy(&self, p: f64, h: f64) -> FluidResult<f64> {
        self.inner.temperature_from_enthalpy(p, h)
    }
    fn temperature_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        self.inner.temperature_from_internal_energy(p, u)
    }
    fn saturation_temperature(&self, p: f64) -> FluidResult<f64> {
        self.inner.saturation_temperature(p)
    }
    fn h_sat_liquid(&self, p: f64) -> FluidResult<f64> {
        self.inner.h_sat_liquid(p)
    }
    fn h_sat_vapor(&self, p: f64) -> FluidResult<f64> {
        self.inner.h_sat_vapor(p)
    }
    fn rho_sat_liquid(&self, p: f64) -> FluidResult<f64> {
        self.inner.rho_sat_liquid(p)
    }
    fn rho_sat_vapor(&self, p: f64) -> FluidResult<f64> {
        self.inner.rho_sat_vapor(p)
    }
    fn critical_pressure(&self) -> f64 {
        self.inner.critical_pressure()
    }
    fn critical_temperature(&self) -> f64 {
        self.inner.critical_temperature()
    }
    fn state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        match self.state_ph_error {
            Some(msg) => Err(FluidError::property(msg)),
            None => self.inner.state_ph(p, h),
        }
    }
    fn enthalpy_pt(&self, p: f64, t: f64) -> FluidResult<f64> {
        self.inner.enthalpy_pt(p, t)
    }
    fn enthalpy_pq(&self, p: f64, q: f64) -> FluidResult<f64> {
        self.inner.enthalpy_pq(p, q)
    }
    fn internal_energy_ph(&self, p: f64, h: f64) -> FluidResult<f64> {
        match self.internal_energy_error {
            Some(msg) => Err(FluidError::property(msg)),
            None => self.inner.internal_energy_ph(p, h),
        }
    }
    fn enthalpy_from_internal_energy(&self, p: f64, u: f64) -> FluidResult<f64> {
        self.inner.enthalpy_from_internal_energy(p, u)
    }
    fn as_real(&self) -> Option<&dyn RealFluidApi> {
        Some(self)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl RealFluidApi for FaultyFluid {
    fn fluid_name(&self) -> &str {
        self.inner.fluid_name()
    }
    fn saturation_pressure(&self, t: f64) -> FluidResult<f64> {
        self.inner.saturation_pressure(t)
    }
    fn saturation_properties(&self, p: f64) -> FluidResult<SatProps> {
        if self.saturation_works {
            self.inner.saturation_properties(p)
        } else {
            Err(FluidError::property("saturation refused"))
        }
    }
    fn surface_tension(&self, p: f64) -> FluidResult<f64> {
        self.inner.surface_tension(p)
    }
    fn transport_props_pt(&self, p: f64, t: f64) -> FluidResult<TransportProps> {
        self.inner.transport_props_pt(p, t)
    }
    fn reporting_properties_ph(&self, p: f64, h: f64) -> ReportingPropertiesPH {
        self.inner.reporting_properties_ph(p, h)
    }
    fn limits(&self) -> FluidLimits {
        self.inner.limits()
    }
    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        self.inner.clamp_to_valid_ph(p, h)
    }
    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        self.inner.clamp_to_valid_pt(p, t)
    }
    fn props_si_ph(&self, o: PropsSiOutput, p: f64, h: f64) -> f64 {
        if self.direct_calls_work {
            self.inner.props_si_ph(o, p, h)
        } else {
            f64::INFINITY
        }
    }
    fn props_si_pq(&self, o: PropsSiOutput, p: f64, q: f64) -> f64 {
        if self.direct_calls_work {
            self.inner.props_si_pq(o, p, q)
        } else {
            f64::INFINITY
        }
    }
    fn fresh_state_ph(&self, p: f64, h: f64) -> FluidResult<PHState> {
        self.inner.fresh_state_ph(p, h)
    }
}

fn tiers() -> (u64, u64, u64, u64) {
    let t = get_solver_diagnostics().state_ph_fallback_count;
    (
        t.fresh_factory,
        t.props_si,
        t.saturation_dome,
        t.last_resort,
    )
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

const P: f64 = 1.0e6;

fn n2() -> RealFluid {
    RealFluid::new("Nitrogen").unwrap()
}

#[test]
fn a_healthy_state_passes_through_without_recording_a_fallback() {
    reset_solver_diagnostics();
    let f = n2();
    let h = f.enthalpy_pt(P, 150.0).unwrap();
    let want = f.state_ph(P, h).unwrap();
    assert_eq!(safe_state_ph(&f, P, h, None).unwrap(), want);
    assert_eq!(tiers(), (0, 0, 0, 0));
}

#[test]
fn the_input_is_clamped_to_the_valid_box_first() {
    let f = n2();
    let l = f.limits();
    // An overshoot far below the compressed-liquid floor still flashes.
    let st = safe_state_ph(&f, 1.5e5, l.hmin - 5e5, None).unwrap();
    assert_eq!(st.phase, FluidPhase::Liquid);
    assert!(st.t.is_finite() && st.rho > 0.0);
    let (cp_, ch) = clamp_to_valid_ph_for(&f, 1.5e5, l.hmin - 5e5);
    assert_eq!(st, f.state_ph(cp_, ch).unwrap());
}

#[test]
fn analytic_models_evaluate_directly_and_unclamped() {
    reset_solver_diagnostics();
    let air = IdealGas::air();
    assert_eq!(clamp_to_valid_ph_for(&air, -1.0, 1e12), (-1.0, 1e12));
    let (p, h) = (1e5, 1005.0 * 300.0);
    assert_eq!(
        safe_state_ph(&air, p, h, None).unwrap(),
        air.state_ph(p, h).unwrap()
    );
    assert_eq!(
        safe_internal_energy_ph(&air, p, h, None).unwrap(),
        air.internal_energy_ph(p, h).unwrap()
    );
    assert_eq!(tiers(), (0, 0, 0, 0));
}

#[test]
fn tier_1_fresh_factory_recovers_an_abort_class_failure_on_a_fresh_state() {
    reset_solver_diagnostics();
    let f = FaultyFluid::new(Some("Aborted(native code called abort())"));
    let h = f.enthalpy_pt(P, 150.0).unwrap();
    let st = safe_state_ph(&f, P, h, None).unwrap();
    assert_eq!(tiers(), (1, 0, 0, 0));
    let want = f.inner.state_ph(P, h).unwrap();
    assert!(rel(st.t, want.t) < 1e-12 && rel(st.rho, want.rho) < 1e-12);
    assert!(rel(st.mu, want.mu) < 1e-12);
    assert!(rel(st.cp.unwrap(), want.cp.unwrap()) < 1e-12);
    // Phase labels exactly as the TypeScript rung computes them: the requested
    // h is compared with the flashed state's own enthalpy, so every
    // single-phase state labels as vapor (sic).
    assert_eq!(st.phase, FluidPhase::Vapor);
}

#[test]
fn a_non_abort_failure_skips_the_fresh_factory_tier() {
    reset_solver_diagnostics();
    let f = FaultyFluid::new(Some("Hmolar is below the minimum value"));
    let h = f.enthalpy_pt(P, 150.0).unwrap();
    safe_state_ph(&f, P, h, None).unwrap();
    assert_eq!(
        tiers(),
        (0, 1, 0, 0),
        "straight to the direct property calls"
    );
}

#[test]
fn tier_2_props_si_recovers_a_failed_cached_path_from_direct_property_calls() {
    reset_solver_diagnostics();
    let f = FaultyFluid::new(Some("saturation solver refused"));
    // Liquid, vapor, supercritical-pressure and in-dome states.
    let sat = f.inner.saturation_properties(P).unwrap();
    let cases = [
        (
            "liquid",
            P,
            f.enthalpy_pt(P, 90.0).unwrap(),
            FluidPhase::Liquid,
        ),
        (
            "vapor",
            P,
            f.enthalpy_pt(P, 200.0).unwrap(),
            FluidPhase::Vapor,
        ),
        (
            "dome",
            P,
            sat.hf + 0.4 * (sat.hg - sat.hf),
            FluidPhase::TwoPhase,
        ),
    ];
    for (label, p, h, phase) in cases {
        let st = safe_state_ph(&f, p, h, Some("test")).unwrap();
        let want = f.inner.state_ph(p, h).unwrap();
        assert_eq!(st.phase, phase, "{label}");
        assert!(rel(st.t, want.t) < 1e-12, "{label} T");
        // In the dome the direct flash reports the EOS's own two-phase
        // density, not the cached-path HEM mixture: only finite and between
        // the saturated densities.
        if phase == FluidPhase::TwoPhase {
            assert!(st.rho > sat.rhog && st.rho < sat.rhof, "{label} rho");
            assert!((0.0..=1.0).contains(&st.quality.unwrap()));
        } else {
            assert!(rel(st.rho, want.rho) < 1e-12, "{label} rho");
            assert_eq!(st.quality, None);
        }
    }
    assert_eq!(tiers(), (0, 3, 0, 0));
}

#[test]
fn tier_2_gives_the_missing_transport_models_their_defaults_not_infinity() {
    // N₂O has no confirmed viscosity/conductivity model: the direct calls
    // fail for them, and the TypeScript `catch` blocks intended mu = 0 and
    // k = undefined (coolprop-wasm's `PropsSI` returns Infinity instead of
    // throwing, which the TypeScript let through; see solver::safe_props).
    reset_solver_diagnostics();
    let n2o = RealFluid::new("NitrousOxide").unwrap();
    let h = n2o.enthalpy_pt(3e6, 300.0).unwrap();
    // Reach the tier with a fluid that fails `state_ph`.
    let f = FaultyFluid {
        inner: n2o,
        state_ph_error: Some("boom"),
        internal_energy_error: None,
        direct_calls_work: true,
        saturation_works: true,
    };
    let st = safe_state_ph(&f, 3e6, h, None).unwrap();
    assert_eq!(tiers(), (0, 1, 0, 0));
    assert!(st.t.is_finite() && st.rho.is_finite());
    assert_eq!(st.mu, 0.0);
    assert_eq!(st.k, None);
    assert!(st.cp.unwrap().is_finite());
}

#[test]
fn tier_3_saturation_dome_reconstructs_an_in_dome_state_when_direct_calls_fail() {
    reset_solver_diagnostics();
    let mut f = FaultyFluid::new(Some("boom"));
    f.direct_calls_work = false;
    let sat = f.inner.saturation_properties(P).unwrap();
    let x = 0.3;
    let h = sat.hf + x * (sat.hg - sat.hf);
    let st = safe_state_ph(&f, P, h, None).unwrap();
    assert_eq!(tiers(), (0, 0, 1, 0));
    assert_eq!(st.phase, FluidPhase::TwoPhase);
    assert_eq!(st.t, sat.tsat);
    assert!((st.quality.unwrap() - x).abs() < 1e-12);
    let rho = 1.0 / (x / sat.rhog + (1.0 - x) / sat.rhof);
    assert!(rel(st.rho, rho) < 1e-12);
    let mu = 1.0 / (x / sat.mug + (1.0 - x) / sat.muf);
    assert!(rel(st.mu, mu) < 1e-12);
    assert_eq!((st.k, st.cp), (None, None));
}

#[test]
fn tier_4_last_resort_returns_the_documented_finite_placeholder_and_is_counted() {
    reset_solver_diagnostics();
    let mut f = FaultyFluid::new(Some("boom"));
    f.direct_calls_work = false;
    f.saturation_works = false;
    let h = f.enthalpy_pt(P, 150.0).unwrap();
    let st = safe_state_ph(&f, P, h, None).unwrap();
    assert_eq!(tiers(), (0, 0, 0, 1));
    assert_eq!(
        st,
        PHState {
            t: 300.0,
            rho: 100.0,
            quality: None,
            mu: 1e-5,
            k: None,
            cp: Some(1000.0),
            phase: FluidPhase::Supercritical,
        }
    );
}

#[test]
fn a_non_finite_input_reaches_the_last_resort_with_a_finite_state_not_an_infinite_one() {
    // The TypeScript `propsSI` rung answered `Infinity` for a NaN input (its
    // `PropsSI` never throws) and counted it as a propsSI recovery; here the
    // rung only accepts a finite (T, ρ), so the cascade ends at the counted
    // last resort.  `clamp_to_valid_ph` propagates NaN (Math.max semantics).
    reset_solver_diagnostics();
    let f = n2();
    let st = safe_state_ph(&f, P, f64::NAN, None).unwrap();
    assert_eq!(tiers(), (0, 0, 0, 1));
    assert!(st.t.is_finite() && st.rho.is_finite());
}

#[test]
fn safe_internal_energy_serves_the_normal_path_unchanged() {
    reset_solver_diagnostics();
    let f = n2();
    let h = f.enthalpy_pt(P, 150.0).unwrap();
    assert_eq!(
        safe_internal_energy_ph(&f, P, h, None).unwrap(),
        f.internal_energy_ph(P, h).unwrap()
    );
    assert_eq!(tiers(), (0, 0, 0, 0));
}

#[test]
fn safe_internal_energy_recovers_through_u_equals_h_minus_p_over_rho() {
    // The EOS's single-phase H–P flash can misroute near the dome edge; the
    // exact identity u = h − P/ρ through the state cascade recovers it.
    reset_solver_diagnostics();
    let mut f = FaultyFluid::new(None);
    f.internal_energy_error = Some("Hmolar is below the minimum value");
    let h = f.enthalpy_pt(P, 150.0).unwrap();
    let u = safe_internal_energy_ph(&f, P, h, Some("ctx")).unwrap();
    let want = f.inner.internal_energy_ph(P, h).unwrap();
    assert!(rel(u, want) < 1e-10, "{u} vs {want}");
    assert_eq!(tiers(), (0, 0, 0, 0), "state_ph itself was healthy");
}
