//! Port of `cavitatingVenturi.test.ts` (scientific tier).
//!
//! The component needs a `RealFluidApi` (vapour pressure `Pv(T)`).  The
//! component-level cases run against a small analytic stand-in EOS
//! (`ToyLiquid`: constant liquid density, `Pv(T)` a steep power law) — same
//! closure, same tolerances; `transition_smoothness_with_nitrous_oxide` runs
//! the real `RealFluid("NitrousOxide")` through the same sweep; the N₂O
//! network cases solve the live real-fluid network.

use openflume_core::math::DetMath;
use std::any::Any;

use openflume_core::components::CavitatingVenturi;
use openflume_core::fluids::{
    FluidCapabilities, FluidError, FluidLimits, FluidModel, FluidResult, IdealGas, PHState,
    REAL_FLUID_CAPABILITIES, RealFluidApi, ReportingPropertiesPH, SatProps, TransportProps,
};

const P_IN: f64 = 5.5158e6;
const T_IN: f64 = 244.26;
const D_THROAT: f64 = 0.0025;
const CD: f64 = 1.0;
const RHO_F: f64 = 1002.0;
/// Stand-in vapour pressure at `T_IN` (N₂O's is ≈ 2.1 MPa).
const P_V: f64 = 2.1e6;

fn a_throat() -> f64 {
    std::f64::consts::PI * (D_THROAT / 2.0).dpowi(2)
}

#[derive(Debug)]
struct ToyLiquid;

fn nope<T>() -> FluidResult<T> {
    Err(FluidError::unsupported("toy EOS"))
}

impl FluidModel for ToyLiquid {
    fn capabilities(&self) -> FluidCapabilities {
        REAL_FLUID_CAPABILITIES
    }
    fn density(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        Ok(RHO_F)
    }
    fn viscosity(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        nope()
    }
    fn cp(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        nope()
    }
    fn cv(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        nope()
    }
    fn enthalpy(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        nope()
    }
    fn internal_energy(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        nope()
    }
    fn temperature_from_enthalpy(&self, _p: f64, _h: f64) -> FluidResult<f64> {
        nope()
    }
    fn temperature_from_internal_energy(&self, _p: f64, _u: f64) -> FluidResult<f64> {
        nope()
    }
    fn saturation_temperature(&self, _p: f64) -> FluidResult<f64> {
        nope()
    }
    fn h_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        nope()
    }
    fn h_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        nope()
    }
    fn rho_sat_liquid(&self, _p: f64) -> FluidResult<f64> {
        nope()
    }
    fn rho_sat_vapor(&self, _p: f64) -> FluidResult<f64> {
        nope()
    }
    fn critical_pressure(&self) -> f64 {
        7.2e6
    }
    fn critical_temperature(&self) -> f64 {
        309.5
    }
    fn state_ph(&self, _p: f64, _h: f64) -> FluidResult<PHState> {
        nope()
    }
    fn enthalpy_pt(&self, _p: f64, _t: f64) -> FluidResult<f64> {
        nope()
    }
    fn enthalpy_pq(&self, _p: f64, _q: f64) -> FluidResult<f64> {
        nope()
    }
    fn internal_energy_ph(&self, _p: f64, _h: f64) -> FluidResult<f64> {
        nope()
    }
    fn enthalpy_from_internal_energy(&self, _p: f64, _u: f64) -> FluidResult<f64> {
        nope()
    }
    fn as_real(&self) -> Option<&dyn RealFluidApi> {
        Some(self)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl RealFluidApi for ToyLiquid {
    fn fluid_name(&self) -> &str {
        "Toy"
    }
    fn saturation_pressure(&self, t: f64) -> FluidResult<f64> {
        if t <= 0.0 {
            return Err(FluidError::property("Temperature must be positive"));
        }
        Ok(P_V * (t / T_IN).dpowi(10))
    }
    fn saturation_properties(&self, _p: f64) -> FluidResult<SatProps> {
        nope()
    }
    fn surface_tension(&self, _p: f64) -> FluidResult<f64> {
        nope()
    }
    fn transport_props_pt(&self, _p: f64, _t: f64) -> FluidResult<TransportProps> {
        nope()
    }
    fn reporting_properties_ph(&self, _p: f64, _h: f64) -> ReportingPropertiesPH {
        ReportingPropertiesPH::default()
    }
    fn limits(&self) -> FluidLimits {
        FluidLimits {
            pmin: 1.0,
            pmax: 1e9,
            hmin: 0.0,
            hmax: 1e7,
            tmin: 182.0,
            tmax: 400.0,
        }
    }
    fn clamp_to_valid_ph(&self, p: f64, h: f64) -> (f64, f64) {
        (p, h)
    }
    fn clamp_to_valid_pt(&self, p: f64, t: f64) -> (f64, f64) {
        (p, t)
    }
}

fn mdot(cv: &CavitatingVenturi, p_out: f64) -> f64 {
    cv.mass_flow(P_IN, p_out, T_IN, &ToyLiquid).unwrap()
}

#[test]
fn cavitating_regime_mdot_matches_analytical_choked_formula_within_1_percent() {
    let expected = CD * a_throat() * (2.0 * RHO_F * (P_IN - P_V)).sqrt();
    let cv = CavitatingVenturi::new(a_throat(), CD, 0.0);
    assert!((mdot(&cv, 1.0e6) - expected).abs() / expected < 0.01);
}

#[test]
fn downstream_independence_mdot_varies_less_than_0_5_percent_well_below_pv() {
    let cv = CavitatingVenturi::new(a_throat(), CD, 0.0);
    let m: Vec<f64> = [1.0e6, 0.8e6, 0.5e6, 0.2e6]
        .iter()
        .map(|&p| mdot(&cv, p))
        .collect();
    let (hi, lo) = (
        m.iter().cloned().fold(f64::MIN, f64::max),
        m.iter().cloned().fold(f64::MAX, f64::min),
    );
    assert!((hi - lo).abs() / hi.abs() < 0.005);
}

#[test]
fn non_cavitating_regime_matches_the_incompressible_orifice_and_depends_on_p_down() {
    let cv = CavitatingVenturi::new(a_throat(), CD, 0.0);
    let p_out1 = 5.0e6;
    let expected1 = CD * a_throat() * (2.0 * RHO_F * (P_IN - p_out1)).sqrt();
    let m1 = mdot(&cv, p_out1);
    assert!((m1 - expected1).abs() / expected1 < 0.01);
    // Higher P_out → lower mdot
    assert!(mdot(&cv, 5.2e6) < m1);
}

#[test]
fn recovery_factor_one_always_chokes_while_zero_recovery_chokes_only_below_pv() {
    let m0 = mdot(&CavitatingVenturi::new(a_throat(), CD, 0.0), 3.0e6);
    let m1 = mdot(&CavitatingVenturi::new(a_throat(), CD, 1.0), 3.0e6);
    // Full recovery: always choked whenever pUp > Pv → the choked flow.
    let choked = CD * a_throat() * (2.0 * RHO_F * (P_IN - P_V)).sqrt();
    assert!((m1 - choked).abs() / choked < 1e-6);
    // …whereas with no recovery the same back pressure (> Pv) is unchoked.
    let unchoked = CD * a_throat() * (2.0 * RHO_F * (P_IN - 3.0e6)).sqrt();
    assert!((m0 - unchoked).abs() / unchoked < 1e-6);
}

#[test]
fn degenerate_inputs_and_non_real_fluids_give_zero_flow() {
    let cv = CavitatingVenturi::new(a_throat(), CD, 0.0);
    assert_eq!(cv.mass_flow(0.0, 1e5, T_IN, &ToyLiquid).unwrap(), 0.0);
    assert_eq!(cv.mass_flow(P_IN, 1e5, 0.0, &ToyLiquid).unwrap(), 0.0);
    assert_eq!(mdot(&cv, P_IN + 1.0), 0.0); // no forward flow
    assert_eq!(
        cv.mass_flow(P_IN, 1e5, T_IN, &IdealGas::air()).unwrap(),
        0.0
    );
    // Upstream already below Pv: plain incompressible orifice.
    let low = cv.mass_flow(1.0e6, 0.5e6, T_IN, &ToyLiquid).unwrap();
    assert!((low - CD * a_throat() * (2.0 * RHO_F * 0.5e6).sqrt()).abs() < 1e-12);
}

#[test]
fn transition_smoothness_mdot_is_continuous_and_derivative_bounded_through_pv() {
    let cv = CavitatingVenturi::new(a_throat(), CD, 0.0);
    let n = 200;
    let (p_min, p_max) = (1.0e6, 5.0e6);
    let p_outs: Vec<f64> = (0..=n)
        .map(|i| p_min + (p_max - p_min) * (i as f64 / n as f64))
        .collect();
    let mdots: Vec<f64> = p_outs.iter().map(|&p| mdot(&cv, p)).collect();

    // No jump: maximum increase across the sweep must stay below 1e-3 kg/s
    let max_increase = mdots
        .windows(2)
        .map(|w| w[1] - w[0])
        .fold(0.0_f64, f64::max);
    assert!(max_increase <= 1e-3, "{max_increase}");

    // Numerical derivative bound (central differences):
    // 0.2 kg/s per MPa = 2e-7 kg/s per Pa
    let mut max_deriv = 0.0_f64;
    for i in 1..mdots.len() - 1 {
        let dp = p_outs[i + 1] - p_outs[i - 1];
        let dm = mdots[i + 1] - mdots[i - 1];
        max_deriv = max_deriv.max((dm / dp).abs());
    }
    assert!(max_deriv < 2e-7, "{max_deriv}");
}

#[test]
fn transition_smoothness_with_nitrous_oxide_mdot_is_continuous_and_derivative_bounded_through_pv() {
    // The TypeScript case: the real RealFluid("NitrousOxide") through the same
    // 200-point sweep.
    let fluid = openflume_core::fluids::RealFluid::new("NitrousOxide").unwrap();
    let cv = CavitatingVenturi::new(a_throat(), CD, 0.0);
    let n = 200;
    let (p_min, p_max) = (1.0e6, 5.0e6);
    let p_outs: Vec<f64> = (0..=n)
        .map(|i| p_min + (p_max - p_min) * (i as f64 / n as f64))
        .collect();
    let mdots: Vec<f64> = p_outs
        .iter()
        .map(|&p| cv.mass_flow(P_IN, p, T_IN, &fluid).unwrap())
        .collect();

    // No jump: maximum increase across the sweep must stay below 1e-3 kg/s
    let max_increase = mdots
        .windows(2)
        .map(|w| w[1] - w[0])
        .fold(0.0_f64, f64::max);
    assert!(max_increase <= 1e-3, "{max_increase}");

    // Numerical derivative bound (central differences): 0.2 kg/s per MPa = 2e-7 kg/s per Pa
    let mut max_deriv = 0.0_f64;
    for i in 1..mdots.len() - 1 {
        let dp = p_outs[i + 1] - p_outs[i - 1];
        let dm = mdots[i + 1] - mdots[i - 1];
        max_deriv = max_deriv.max((dm / dp).abs());
    }
    assert!(max_deriv < 2e-7, "{max_deriv}");
}

/// `validateNetwork` cases of the "CavitatingVenturi component" block.
mod validation {
    use super::*;
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    fn make_config(fluid: Value) -> Value {
        json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": fluid,
            "nodes": [
                { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": T_IN },
                { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": P_V * 0.5, "temperature": T_IN },
            ],
            "branches": [{ "id": "cv", "from": "in", "to": "out",
                           "component": { "type": "cavitatingVenturi", "throatArea": a_throat(), "cd": CD } }],
        })
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    #[test]
    fn validates_with_zero_errors_for_real_fluid() {
        let cfg =
            make_config(json!({ "model": "realFluid", "params": { "fluidName": "NitrousOxide" } }));
        assert_eq!(validate(&cfg), Vec::<String>::new());
    }

    #[test]
    fn rejects_non_real_fluid_model() {
        let cfg = make_config(json!({ "model": "incompressible", "preset": "water" }));
        assert!(validate(&cfg).iter().any(|e| e.contains("realFluid")));
    }
}

mod network_nitrous_oxide {
    use openflume_core::config::decode_network_config;
    use openflume_core::fluids::{FluidModel, RealFluid, RealFluidApi};
    use serde_json::json;

    use super::{CD, P_IN, T_IN, a_throat};

    fn p_v() -> f64 {
        RealFluid::new("NitrousOxide")
            .unwrap()
            .saturation_pressure(T_IN)
            .unwrap()
    }

    fn rho_f() -> f64 {
        RealFluid::new("NitrousOxide")
            .unwrap()
            .density(P_IN, T_IN)
            .unwrap()
    }

    fn solve_mdot(p_out: f64) -> f64 {
        let c = decode_network_config(&json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
            "nodes": [
                { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": T_IN },
                { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": p_out, "temperature": T_IN }
            ],
            "branches": [{ "id": "cv", "from": "in", "to": "out",
                "component": { "type": "cavitatingVenturi", "throatArea": a_throat(), "cd": CD } }]
        }))
        .unwrap();
        let r = openflume_core::solver::solve_steady(&c, Default::default()).unwrap();
        assert!(r.converged, "P_out={p_out}");
        r.branches["cv"].mdot
    }

    #[test]
    fn network_cavitating_regime_with_nitrous_oxide() {
        let expected = CD * a_throat() * (2.0 * rho_f() * (P_IN - p_v())).sqrt();
        assert!((solve_mdot(1.0e6) - expected).abs() / expected < 0.01);
    }

    #[test]
    fn network_downstream_independence_with_nitrous_oxide() {
        let mdots: Vec<f64> = [1.0e6, 0.8e6, 0.5e6]
            .iter()
            .map(|p| solve_mdot(*p))
            .collect();
        let max = mdots.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let min = mdots.iter().copied().fold(f64::INFINITY, f64::min);
        assert!((max - min).abs() / max.abs() < 0.005);
    }

    #[test]
    fn network_non_cavitating_regime_with_nitrous_oxide() {
        // P_out = 5.0 MPa → small ΔP, no cavitation expected.
        let p_out1 = 5.0e6;
        let expected1 = CD * a_throat() * (2.0 * rho_f() * (P_IN - p_out1)).sqrt();
        let m1 = solve_mdot(p_out1);
        assert!((m1 - expected1).abs() / expected1 < 0.01);
        // Higher P_out → lower mdot.
        assert!(solve_mdot(5.2e6) < m1);
    }
}
