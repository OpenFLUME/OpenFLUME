//! Heat-pipe and thermoelectric conductors and phase-change solid nodes.
//!
//!  A. Heat pipe: closures against a hand calculation from HEOS saturation
//!     properties; entrainment and sonic limits against the worked example
//!     of the NASA Heat Pipe Design Handbook (B&K Engineering 1979, NTRS
//!     19810065690, §5.3.4); reversal symmetry; a network where the
//!     capillary limit caps the heat rate.
//!  B. Thermoelectric module: ideal equations against a hand calculation,
//!     the vendor-rating conversion round trip, a vendor datasheet, and the
//!     network energy balance (hot side receives Q_c + P).
//!  C. Phase change: constant heating of an insulated node against the
//!     closed-form enthalpy history, with time steps that cross the whole
//!     melting range in one step.
//!  D. Exact thermal Jacobian against central finite differences.
//!  E. Validation messages.

use openflume_core::math::DetMath;

mod support;

use openflume_core::heat_pipe::{HeatPipeLimit, HeatPipeModel, STANDARD_GRAVITY, WickModel};
use openflume_core::phase_change::PhaseChangeModel;
use openflume_core::schema::HeatPipeSpec;
use openflume_core::solver::{
    ThermalOptions, build_solver_context, create_initial_state, probe_thermal_subsystem,
};
use openflume_core::thermoelectric::{ModuleProperties, ThermoelectricModel};
use openflume_core::validate::validate_network;
use openflume_heos::{HeosState, InputPair};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

fn rel(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

/// Saturation properties straight from HEOS: (P, ρ_l, ρ_v, μ_l, μ_v, h_fg,
/// σ, k_l).
fn heos_sat(fluid: &str, t: f64) -> [f64; 8] {
    let mut s = HeosState::by_name(fluid).unwrap();
    s.update(InputPair::QT, 0.0, t).unwrap();
    let (p, rl, hl) = (s.p(), s.rhomass(), s.hmass().unwrap());
    let (mul, kl, sig) = (
        s.viscosity().unwrap(),
        s.conductivity().unwrap(),
        s.surface_tension().unwrap(),
    );
    s.update(InputPair::QT, 1.0, t).unwrap();
    let (rv, hv, muv) = (s.rhomass(), s.hmass().unwrap(), s.viscosity().unwrap());
    [p, rl, rv, mul, muv, hv - hl, sig, kl]
}

fn screen_pipe() -> Value {
    json!({
        "fluid": "water", "wickType": "screen",
        "evaporatorLength": 0.1, "adiabaticLength": 0.3, "condenserLength": 0.1,
        "outerDiameter": 0.0127, "wallThickness": 0.0005, "wallConductivity": 390,
        "wickThickness": 0.0006, "meshNumber": 3937, "wireDiameter": 8e-5,
        "wickSolidConductivity": 390, "tiltAngle": 5
    })
}

fn model(v: Value) -> HeatPipeModel {
    let spec: HeatPipeSpec = serde_json::from_value(v).unwrap();
    HeatPipeModel::from_spec(&spec).unwrap()
}

/* ============================== A. Heat pipe ============================== */

mod heat_pipe {
    use super::*;
    use std::f64::consts::PI;

    /// Every closure of the module, recomputed term by term from the
    /// formulas in `heat_pipe` with HEOS properties.  T_v = 323 K is a
    /// table knot, so the tabulated properties equal HEOS exactly and the
    /// only difference is operation order (1e-12 relative).
    #[test]
    fn closures_match_a_hand_calculation_from_heos_properties() {
        let m = model(screen_pipe());
        let e = m.evaluate(333.0, 313.0);
        let [p, rl, rv, mul, muv, hfg, sig, kl] = heos_sat("Water", 323.0);
        let (ro, ri, rvap) = (0.00635, 0.00585, 0.00525);
        let (le, la, lc) = (0.1, 0.3, 0.1);
        let l_eff = 0.5 * le + la + 0.5 * lc;
        let (n, d, ks) = (3937.0, 8e-5, 390.0);
        let eps = 1.0 - 1.05 * PI * n * d / 4.0;
        let k_perm = d * d * eps.dpowi(3) / (122.0 * (1.0 - eps).dpowi(2));
        let r_eff = 1.0 / (2.0 * n);
        let r_hw = (1.0 / n - d) / 2.0;
        let k_eff =
            kl * ((kl + ks) - (1.0 - eps) * (kl - ks)) / ((kl + ks) + (1.0 - eps) * (kl - ks));
        let a_v = PI * rvap * rvap;
        let a_w = PI * (ri * ri - rvap * rvap);
        let r_total = (ro / ri).dln() / (2.0 * PI * 390.0) * (1.0 / le + 1.0 / lc)
            + (ri / rvap).dln() / (2.0 * PI * k_eff) * (1.0 / le + 1.0 / lc)
            + 8.0 * muv * l_eff * 323.0 / (PI * rvap.dpowi(4) * rv * rv * hfg * hfg);
        let psi = 5.0 * PI / 180.0;
        let head = 2.0 * sig / r_eff
            - rl * STANDARD_GRAVITY * (0.5 * psi.dsin() + 2.0 * rvap * psi.dcos());
        let per_watt =
            l_eff * (mul / (rl * k_perm * a_w * hfg) + 8.0 * muv / (PI * rvap.dpowi(4) * rv * hfg));
        let capillary = head / per_watt;
        let sonic = 0.474 * a_v * hfg * (rv * p).sqrt();
        let viscous = a_v * rvap * rvap * hfg * rv * p / (16.0 * muv * l_eff);
        let entrainment = a_v * hfg * (sig * rv / (2.0 * r_hw)).sqrt();
        let boiling = 2.0 * PI * le * k_eff * 323.0 / (hfg * rv * (ri / rvap).dln())
            * (2.0 * sig / 2.54e-7 - 2.0 * sig / r_eff);
        let tol = 1e-12;
        assert!(
            rel(e.conductance, 1.0 / r_total) < tol,
            "G {}",
            e.conductance
        );
        assert!(rel(e.limits.capillary, capillary) < tol);
        assert!(rel(e.limits.sonic, sonic) < tol);
        assert!(rel(e.limits.viscous, viscous) < tol);
        assert!(rel(e.limits.entrainment, entrainment) < tol);
        assert!(rel(e.limits.boiling, boiling) < tol);
        assert_eq!(e.governing, HeatPipeLimit::Capillary);
        let demand = 20.0 / r_total;
        assert!(rel(e.demand, demand) < tol);
        assert!(rel(e.q, demand.min(capillary)) < tol);
        assert_eq!(e.at_limit(), demand > capillary);
    }

    /// NASA Heat Pipe Design Handbook §5.3.4(b), ammonia at 0 °C, vapor
    /// core 6.45 mm, characteristic dimension z = 3.87e-4 m (= 2 r_h,w):
    /// Q_e = 626 W with ρ_v = 3.391 kg/m³, σ = 0.026 N/m, h_fg = 1.27e6
    /// J/kg.  The model uses HEOS properties, so the reference is scaled by
    /// the property ratio √(ρ_v σ)·h_fg.  Tolerance 0.3 %: 626 W and the
    /// handbook properties are printed to 3–4 digits, z to 3, and the 1 K
    /// property table interpolates at 273.15 K.
    #[test]
    fn entrainment_limit_matches_the_nasa_handbook_example() {
        let m = model(json!({
            "fluid": "ammonia", "wickType": "custom",
            "evaporatorLength": 0.08, "adiabaticLength": 0.84, "condenserLength": 0.08,
            "outerDiameter": 0.0127, "wallThickness": 0.0005, "wallConductivity": 200,
            "wickThickness": (0.0127 - 0.001 - 0.00645) / 2.0,
            "permeability": 1e-10, "poreRadius": 1.935e-4, "wickEffectiveConductivity": 5
        }));
        let e = m.evaluate(274.15, 272.15);
        let [_, _, rv, _, _, hfg, sig, _] = heos_sat("Ammonia", 273.15);
        let scale = ((rv * sig) / (3.391 * 0.026)).sqrt() * (hfg / 1.27e6);
        let reference = 626.0 * scale;
        assert!(
            rel(e.limits.entrainment, reference) < 3e-3,
            "{} vs {reference}",
            e.limits.entrainment
        );
    }

    /// The same handbook example gives the sonic axial flux 0.834e9 W/m²
    /// for ammonia at 0 °C, a Volume II derived property.  That value is
    /// Levy's choked-flow form ρ_v h_fg √(γ R T / (2(γ + 1))) (Levy 1968)
    /// with the handbook's ρ_v and h_fg and the ideal-gas γ = c_p0/c_v0
    /// from HEOS, reproduced within 1 % (the handbook prints 3 digits).
    /// OpenFLUME uses Busse's (1973) 0.474 h_fg √(ρ_v P_v), 12.6 % lower
    /// for this state: a recorded difference between two published forms.
    #[test]
    fn sonic_limit_is_busses_form_and_the_handbook_value_is_levys() {
        let m = model(json!({
            "fluid": "ammonia", "wickType": "custom",
            "evaporatorLength": 0.08, "adiabaticLength": 0.84, "condenserLength": 0.08,
            "outerDiameter": 0.0127, "wallThickness": 0.0005, "wallConductivity": 200,
            "wickThickness": (0.0127 - 0.001 - 0.00645) / 2.0,
            "permeability": 1e-10, "poreRadius": 1.935e-4, "wickEffectiveConductivity": 5
        }));
        let e = m.evaluate(274.15, 272.15);
        let a_v = PI * m.r_vapor * m.r_vapor;
        let busse_flux = e.limits.sonic / a_v;
        let mut s = HeosState::by_name("Ammonia").unwrap();
        s.update(InputPair::QT, 1.0, 273.15).unwrap();
        let r_gas = s.gas_constant() / s.molar_mass();
        let cp0 = s.cp0mass().unwrap();
        let gamma0 = cp0 / (cp0 - r_gas);
        let levy_flux = 3.391 * 1.27e6 * (gamma0 * r_gas * 273.15 / (2.0 * (gamma0 + 1.0))).sqrt();
        assert!(rel(levy_flux, 0.834e9) < 0.01, "Levy {levy_flux}");
        let ratio = busse_flux / 0.834e9;
        assert!((ratio - 0.874).abs() < 0.005, "Busse / handbook = {ratio}");
    }

    /// The corner of min(G·ΔT, Q_max) is blended over |D − Q_max| < w,
    /// w = 0.01·Q_max.  ΔT is swept through the band at T_v = 323.3 K
    /// (0.3 K from a property-table knot).  Outside the band q equals
    /// min(D, Q_max) bit for bit; inside it lies in [min − w/4, min].  The
    /// Dual slope dq/dT_from matches central differences (δ = 1e-6 K) to
    /// 1e-6 relative: q is smooth in the band, so the FD truncation error
    /// is O(δ²) on top of rounding of order 1e-10/δ.  The reported margin
    /// and `at_limit` use the unblended D and Q_max.
    #[test]
    fn the_limit_corner_is_blended_within_a_quarter_of_the_band() {
        use openflume_core::dual::{constant, variable};
        let m = model(screen_pipe());
        let tv = 323.3;
        let at = |dt: f64| m.evaluate(tv + 0.5 * dt, tv - 0.5 * dt);
        // ΔT where D = Q_max (D − Q_max rises with ΔT at fixed T_v).
        let (mut lo, mut hi) = (0.0, 100.0);
        assert!(at(hi).demand > at(hi).q_limit);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if at(mid).demand < at(mid).q_limit {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let dt_knee = 0.5 * (lo + hi);
        let g = at(dt_knee).conductance;
        let mut inside = 0;
        for k in -300..=300 {
            let dt = dt_knee * (1.0 + f64::from(k) * 1e-4);
            let e = at(dt);
            let w = 0.01 * e.q_limit;
            let exact = e.demand.min(e.q_limit);
            if (e.demand - e.q_limit).abs() >= w {
                assert_eq!(e.q, exact, "dt {dt}");
            } else {
                inside += 1;
                assert!(e.q <= exact && e.q >= exact - 0.25 * w, "dt {dt}: {e:?}");
                let (tf, tt) = (tv + 0.5 * dt, tv - 0.5 * dt);
                let d = m.evaluate(variable(tf), constant(tt)).q.d;
                let delta = 1e-6;
                let fd =
                    (m.evaluate(tf + delta, tt).q - m.evaluate(tf - delta, tt).q) / (2.0 * delta);
                assert!((d - fd).abs() < 1e-6 * g, "dt {dt}: {d} vs {fd}");
            }
            assert_eq!(e.at_limit(), e.demand >= e.q_limit);
            let margin = 1.0 - exact / e.q_limit;
            assert_eq!(e.margin(), margin);
        }
        assert!(inside > 100, "{inside} samples in the band");
        let mid = at(dt_knee);
        assert!((mid.q - (mid.q_limit - 0.0025 * mid.q_limit)).abs() < 1e-6 * mid.q_limit);
    }

    /// Through ΔT = 0 the heat rate passes through 0 from both sides.  At
    /// −30° tilt the reversed pipe has no capillary head, so Q_max = 0 in
    /// reverse; the band width scales with Q_max and is empty there, and
    /// the reversed pipe carries exactly 0 W.  Forward, G·ΔT is far below
    /// the limit and q = G·ΔT exactly.
    #[test]
    fn the_heat_rate_is_continuous_through_reversal() {
        let mut v = screen_pipe();
        v["tiltAngle"] = json!(-30);
        let m = model(v);
        let t = 323.3;
        assert_eq!(m.evaluate(t, t).q, 0.0);
        for eps in [1e-9, 1e-6, 1e-3, 0.1] {
            let fwd = m.evaluate(t + 0.5 * eps, t - 0.5 * eps);
            let rev = m.evaluate(t - 0.5 * eps, t + 0.5 * eps);
            assert_eq!(fwd.q, fwd.demand, "eps {eps}");
            assert_eq!(rev.q_limit, 0.0, "eps {eps}");
            assert_eq!(rev.q, 0.0, "eps {eps}");
            assert!(fwd.q > 0.0 && fwd.q <= fwd.conductance * eps * (1.0 + 1e-12));
        }
        // Without tilt both directions carry ±G·ΔT near ΔT = 0.
        let mut v = screen_pipe();
        v["tiltAngle"] = json!(0);
        let m = model(v);
        let eps = 1e-3;
        let fwd = m.evaluate(t + 0.5 * eps, t - 0.5 * eps);
        let rev = m.evaluate(t - 0.5 * eps, t + 0.5 * eps);
        assert_eq!(fwd.q, -rev.q);
        assert_eq!(fwd.q, fwd.demand);
    }

    /// With equal evaporator and condenser lengths and no tilt the pipe is
    /// symmetric: swapping the endpoint temperatures flips the sign.
    #[test]
    fn a_symmetric_pipe_reverses_exactly() {
        let mut v = screen_pipe();
        v["tiltAngle"] = json!(0);
        let m = model(v);
        let a = m.evaluate(331.7, 318.2);
        let b = m.evaluate(318.2, 331.7);
        assert_eq!(a.q, -b.q);
        assert_eq!(a.limits, b.limits);
    }

    /// A tilted pipe against gravity in parallel with a weak conduction
    /// path: the demand exceeds the capillary limit, the pipe carries
    /// exactly the limit at the converged vapor temperature and the
    /// conduction path takes the rest.  Energy balance to 1e-9 W.
    #[test]
    fn the_capillary_limit_caps_the_heat_rate_in_a_network() {
        let mut hp = screen_pipe();
        hp["kind"] = json!("heatPipe");
        hp["tiltAngle"] = json!(10);
        let config = cfg(json!({
            "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200, "relaxation": 1 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
                { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
            "solidNodes": [
                { "id": "evap", "type": "solid", "temperature": 340, "mass": 1, "cp": 400, "heatInput": 120 },
                { "id": "sink", "type": "ambient", "temperature": 300 }
            ],
            "conductors": [
                { "id": "hp", "from": "evap", "to": "sink", "type": hp },
                { "id": "leak", "from": "evap", "to": "sink", "type": { "kind": "conduction", "k": 1, "area": 0.5, "length": 0.5 } }
            ]
        }));
        let r = steady(&config);
        let c = r.conductors.as_ref().unwrap();
        let hp = &c["hp"];
        let info = hp.heat_pipe.as_ref().unwrap();
        assert!(info.at_limit, "{info:?}");
        assert_eq!(info.limit_margin, 0.0);
        assert_eq!(info.governing_limit, "capillary");
        assert!(rel(hp.heat_rate, info.limit_heat_rate) < 1e-12);
        assert!((hp.heat_rate + c["leak"].heat_rate - 120.0).abs() < 1e-9);
    }
}

/* ========================== B. Thermoelectric ============================= */

mod thermoelectric {
    use super::*;

    fn te(alpha: f64, r: f64, k: f64, current: f64) -> ThermoelectricModel {
        ThermoelectricModel {
            props: ModuleProperties {
                seebeck: alpha,
                resistance: r,
                conductance: k,
            },
            current,
            current_schedule: None,
            count: 1.0,
        }
    }

    /// α = 0.05 V/K, R = 2 Ω, K = 0.5 W/K, I = 3 A, T_c = 280 K, T_h =
    /// 310 K: Q_c = 0.05·3·280 − ½·9·2 − 0.5·30 = 42 − 9 − 15 = 18 W;
    /// Q_h = 0.05·3·310 + 9 − 15 = 40.5 W; P = 22.5 W = α I ΔT + I² R =
    /// 4.5 + 18; COP = 0.8; V = 0.05·30 + 6 = 7.5 V = P / I.  Exact in
    /// binary to 1e-13 W.
    #[test]
    fn ideal_equations_match_a_hand_calculation() {
        let m = te(0.05, 2.0, 0.5, 3.0);
        let h = m.heats(3.0, 280.0, 310.0);
        assert!((h.q_cold - 18.0).abs() < 1e-13);
        assert!((h.q_hot - 40.5).abs() < 1e-13);
        assert!((m.voltage(3.0, 280.0, 310.0) - 7.5).abs() < 1e-13);
    }

    /// The lumped properties from the ratings reproduce the ratings through
    /// the ideal equations: I_max = α T_c / R, ΔT_max = α² T_c² / (2 R K),
    /// V_max = α ΔT_max + I_max R.  1e-12 relative.
    #[test]
    fn rating_conversion_round_trips() {
        let (imax, vmax, dtmax, th) = (6.1, 16.0, 70.0, 300.15);
        let p = ModuleProperties::from_ratings(imax, vmax, dtmax, th);
        let tc = th - dtmax;
        let (a, r, k) = (p.seebeck, p.resistance, p.conductance);
        assert!(rel(a * tc / r, imax) < 1e-12);
        assert!(rel(a * a * tc * tc / (2.0 * r * k), dtmax) < 1e-12);
        assert!(rel(a * dtmax + imax * r, vmax) < 1e-12);
        // At I_max and T_c the cold side absorbs nothing (the ΔT_max point).
        let h = te(a, r, k, imax).heats(imax, tc, th);
        assert!(h.q_cold.abs() < 1e-12);
    }

    /// Thermonamic TEC1-12706 datasheet (Th = 27 °C: ΔT_max 70 K, U_max
    /// 16.0 V, I_max 6.1 A, Q_c,max 61.4 W at ΔT = 0, AC resistance 1.8–2.2
    /// Ω; https://www.thermonamic.com/TEC1-12706-English-%2020220521.pdf).
    /// The converted R = 2.011 Ω lies in the stated range; the predicted
    /// Q_c at I_max and ΔT = 0 is 60.18 W, 2.0 % below the rated 61.4 W.
    /// That gap is the ideal model against the vendor's measured rating,
    /// recorded here with its sign; the datasheet tolerance is ±10 %.
    #[test]
    fn vendor_datasheet_qmax_within_the_recorded_gap() {
        let th = 300.15;
        let p = ModuleProperties::from_ratings(6.1, 16.0, 70.0, th);
        assert!(
            p.resistance > 1.8 && p.resistance < 2.2,
            "R {}",
            p.resistance
        );
        let q = te(p.seebeck, p.resistance, p.conductance, 6.1)
            .heats(6.1, th, th)
            .q_cold;
        let gap = q / 61.4 - 1.0;
        assert!((gap + 0.0199).abs() < 1e-3, "Qmax {q} W, gap {gap}");
    }

    /// A cooled stage with a 5 W load on a module rejecting to an ambient
    /// through a fixed conductance: the stage settles where Q_c = 5 W, and
    /// the sink conductor carries Q_c + P.  Energy balance 1e-9 W.
    #[test]
    fn hot_side_receives_the_pumped_heat_plus_the_electrical_power() {
        let config = cfg(json!({
            "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200, "relaxation": 1 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
                { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
            "solidNodes": [
                { "id": "stage", "type": "solid", "temperature": 290, "mass": 0.1, "cp": 900, "heatInput": 5 },
                { "id": "sink", "type": "solid", "temperature": 305, "mass": 0.5, "cp": 900 },
                { "id": "air", "type": "ambient", "temperature": 298.15 }
            ],
            "conductors": [
                { "id": "tec", "from": "stage", "to": "sink", "type": {
                    "kind": "thermoelectric", "imax": 6.1, "vmax": 16.0, "deltaTmax": 70, "ratedHotTemperature": 300.15, "current": 2.5 } },
                { "id": "fins", "from": "sink", "to": "air", "type": { "kind": "conduction", "k": 2, "area": 1, "length": 1 } }
            ]
        }));
        let r = steady(&config);
        let c = r.conductors.as_ref().unwrap();
        let tec = &c["tec"];
        let info = tec.thermoelectric.as_ref().unwrap();
        assert!((tec.heat_rate - 5.0).abs() < 1e-9);
        assert!((c["fins"].heat_rate - info.heat_rejected).abs() < 1e-9);
        assert!((info.heat_rejected - tec.heat_rate - info.power).abs() < 1e-9);
        assert!((info.power - info.voltage * info.current).abs() < 1e-9);
        assert!(rel(info.cop, tec.heat_rate / info.power) < 1e-12);
        let s = r.solid_nodes.as_ref().unwrap();
        assert!(
            s["stage"].temperature < 298.15,
            "the stage is below ambient"
        );
    }

    /// A `currentSchedule` drives the module in a transient solve; the
    /// recorded current follows the schedule at every accepted time.
    #[test]
    fn current_schedule_drives_the_recorded_current() {
        let config = cfg(json!({
            "settings": { "mode": "transient", "dt": 1, "endTime": 10, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 1 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
                { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
            "solidNodes": [
                { "id": "stage", "type": "solid", "temperature": 298.15, "mass": 0.1, "cp": 900 },
                { "id": "air", "type": "ambient", "temperature": 298.15 }
            ],
            "conductors": [
                { "id": "tec", "from": "stage", "to": "air", "type": {
                    "kind": "thermoelectric", "seebeck": 0.053, "resistance": 2, "conductance": 0.53,
                    "current": 0, "currentSchedule": [[0, 0], [10, 5]] } }
            ]
        }));
        let r = transient(&config);
        let h = r.conductors.as_ref().unwrap()["tec"]
            .thermoelectric
            .as_ref()
            .unwrap()
            .clone();
        for (t, i) in r.times.iter().zip(&h.current) {
            assert!((i - 0.5 * t).abs() < 1e-12, "t {t} I {i}");
        }
        let stage = &r.solid_nodes.as_ref().unwrap()["stage"].temperature;
        assert!(*stage.last().unwrap() < 298.15);
    }
}

/* ============================ C. Phase change ============================= */

mod phase_change {
    use super::*;

    const M: f64 = 2.0;
    const CP: f64 = 2000.0;
    const L: f64 = 200_000.0;
    const TM: f64 = 310.0;
    const DTM: f64 = 2.0;
    const T0: f64 = 300.0;
    const Q: f64 = 100.0;

    /// The blended melt fraction in closed form: the linear ramp over
    /// [T_m − ΔT_m/2, T_m + ΔT_m/2] with each corner replaced by the
    /// parabola that joins it with matching slope over ±0.01·ΔT_m.
    fn blended_fraction(t: f64) -> f64 {
        let b = 0.01;
        let x = (t - (TM - 0.5 * DTM)) / DTM;
        if x <= -b || x >= 1.0 + b {
            if x <= -b { 0.0 } else { 1.0 }
        } else if x < b {
            (x + b) * (x + b) / (4.0 * b)
        } else if x <= 1.0 - b {
            x
        } else {
            1.0 - (1.0 + b - x) * (1.0 + b - x) / (4.0 * b)
        }
    }

    /// Exact temperature of an insulated node heated at Q from T0:
    /// m·(cp (T − T0) + L f(T)) = Q t, inverted by bisection to 1e-12 K
    /// (h is strictly increasing in T).
    fn exact_t(t: f64) -> f64 {
        let e = Q * t / M;
        let h = |temp: f64| CP * (temp - T0) + L * blended_fraction(temp);
        let (mut lo, mut hi) = (T0, T0 + e / CP + 1.0);
        while hi - lo > 1e-12 {
            let mid = 0.5 * (lo + hi);
            if h(mid) < e {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    fn config(dt: f64) -> Value {
        json!({
            "settings": { "mode": "transient", "dt": dt, "endTime": 6000, "tolerance": 1e-10, "maxIterations": 100, "relaxation": 1 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
                { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
            "solidNodes": [
                { "id": "pcm", "type": "solid", "temperature": T0, "mass": M, "cp": CP, "heatInput": Q,
                  "phaseChange": { "meltingTemperature": TM, "latentHeat": L, "meltingRange": DTM } }
            ]
        })
    }

    /// Backward Euler with the enthalpy form telescopes: after n steps
    /// m·(h(T_n) − h(T0)) = n Q Δt for any Δt.  The melt takes 4000 s; a
    /// 1500 s step jumps over the 2 K range and still lands on the exact
    /// enthalpy.  Tolerance 1e-6 K, the thermal Newton's convergence bar
    /// (100 × tolerance on the step).
    #[test]
    fn enthalpy_is_conserved_across_the_melting_range_for_any_step() {
        for dt in [10.0, 1500.0] {
            let r = transient(&cfg(config(dt)));
            let s = &r.solid_nodes.as_ref().unwrap()["pcm"];
            let f = s.melt_fraction.as_ref().unwrap();
            let pc = PhaseChangeModel {
                melting_temperature: TM,
                latent_heat: L,
                melting_range: DTM,
            };
            for ((t, temp), frac) in r.times.iter().zip(&s.temperature).zip(f) {
                let exact = exact_t(*t);
                assert!(
                    (temp - exact).abs() < 1e-6,
                    "dt {dt} t {t}: {temp} vs {exact}"
                );
                assert_eq!(*frac, pc.melt_fraction(*temp));
            }
            assert_eq!(*f.last().unwrap(), 1.0, "fully melted at 6000 s");
        }
    }

    /// The melt fraction is linear in T over the range and clamped outside,
    /// with C¹ corners: at the solidus and liquidus it sits a quarter of
    /// the band (0.0025) inside the ramp, and the slope is half the ramp
    /// slope there.  Values to 1e-14, slopes exact.
    #[test]
    fn melt_fraction_is_a_linear_ramp_over_the_range() {
        let pc = PhaseChangeModel {
            melting_temperature: TM,
            latent_heat: L,
            melting_range: DTM,
        };
        assert_eq!(pc.melt_fraction(308.9), 0.0);
        assert!((pc.melt_fraction(309.5) - 0.25).abs() < 1e-14);
        assert!((pc.melt_fraction(310.0) - 0.5).abs() < 1e-14);
        assert_eq!(pc.melt_fraction(311.2), 1.0);
        assert_eq!(pc.melt_fraction_slope(310.0), 0.5);
        assert_eq!(pc.melt_fraction_slope(312.0), 0.0);
        assert!((pc.melt_fraction(309.0) - 0.0025).abs() < 1e-14);
        assert!((pc.melt_fraction(311.0) - 0.9975).abs() < 1e-14);
        assert!((pc.melt_fraction_slope(309.0) - 0.25).abs() < 1e-14);
        assert!((pc.melt_fraction_slope(311.0) - 0.25).abs() < 1e-14);
        assert_eq!(pc.melt_fraction(308.97), 0.0);
        assert_eq!(pc.melt_fraction(311.03), 1.0);
        for k in 0..=400 {
            let t = 308.9 + f64::from(k) * 0.0055;
            assert!(
                (pc.melt_fraction(t) - blended_fraction(t)).abs() < 1e-14,
                "{t}"
            );
        }
    }

    /// A steady solve reports the melt fraction at the converged T.
    #[test]
    fn steady_reports_the_melt_fraction() {
        let mut v = config(1.0);
        v["settings"] =
            json!({ "mode": "steady", "tolerance": 1e-10, "maxIterations": 100, "relaxation": 1 });
        v["solidNodes"][0]["heatInput"] = json!(0);
        v["solidNodes"][0]["temperature"] = json!(309.5);
        v["solidNodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "amb", "type": "ambient", "temperature": 309.5 }));
        v["conductors"] = json!([{ "id": "c", "from": "pcm", "to": "amb", "type": { "kind": "conduction", "k": 1, "area": 1, "length": 1 } }]);
        let r = steady(&cfg(v));
        let s = &r.solid_nodes.as_ref().unwrap()["pcm"];
        assert!((s.melt_fraction.unwrap() - 0.25).abs() < 1e-9);
    }
}

/* ======================= D. Jacobian vs central FD ======================== */

/// Thermal residual Jacobian with a heat pipe below and one at its limit,
/// a thermoelectric module and a phase-change node in its melting range,
/// against central differences of the residual (δ = 1e-4 K).  The probe
/// temperatures keep every kink (property-table knots at integer K, melting
/// range edges, the demand = limit switch) at least 0.05 K away.
/// Tolerance 1e-6 relative to the row scale: the FD truncation error of
/// these smooth pieces is O(δ²).
#[test]
fn thermal_jacobian_matches_central_differences() {
    let mut hp_a = screen_pipe();
    hp_a["kind"] = json!("heatPipe");
    let mut hp_b = hp_a.clone();
    hp_b["tiltAngle"] = json!(10);
    let config = cfg(json!({
        "settings": { "mode": "transient", "dt": 5, "endTime": 5, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 1 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
            { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
        "solidNodes": [
            { "id": "s1", "type": "solid", "temperature": 330.2, "mass": 1, "cp": 400 },
            { "id": "s2", "type": "solid", "temperature": 329.0, "mass": 1, "cp": 400 },
            { "id": "s3", "type": "solid", "temperature": 360.3, "mass": 1, "cp": 400 },
            { "id": "s4", "type": "solid", "temperature": 300.1, "mass": 1, "cp": 400 },
            { "id": "s5", "type": "solid", "temperature": 310.37, "mass": 0.5, "cp": 1800,
              "phaseChange": { "meltingTemperature": 310, "latentHeat": 180000, "meltingRange": 1.5 } }
        ],
        "conductors": [
            { "id": "hpA", "from": "s1", "to": "s2", "type": hp_a },
            { "id": "hpB", "from": "s3", "to": "s4", "type": hp_b },
            { "id": "te", "from": "s5", "to": "s4", "type": {
                "kind": "thermoelectric", "seebeck": 0.053, "resistance": 2, "conductance": 0.53, "current": 3 } }
        ]
    }));
    let ctx = build_solver_context(&config).unwrap();
    let state = create_initial_state(&ctx, &config).unwrap();
    let mut prev = create_initial_state(&ctx, &config).unwrap();
    for (k, t) in prev.solid_t.iter_mut().enumerate() {
        *t -= 0.4 + 0.1 * k as f64;
    }
    let opts = || ThermalOptions {
        dt: Some(5.0),
        prev_state: Some(&prev),
        t: None,
    };
    // hpB sits on its capillary limit at this state, hpA below it.
    let hp = |a: &str, b: &str, from: &str| {
        let i = |id: &str| ctx.solid_node_index[id];
        let mut v = screen_pipe();
        if from == "s3" {
            v["tiltAngle"] = json!(10);
        }
        model(v).evaluate(state.solid_t[i(a)], state.solid_t[i(b)])
    };
    assert!(!hp("s1", "s2", "s1").at_limit());
    assert!(hp("s3", "s4", "s3").at_limit());

    let probe = probe_thermal_subsystem(&ctx, &state, opts(), None, None).unwrap();
    let n = ctx.n_solid;
    let t0: Vec<f64> = ctx
        .solid_unknowns
        .iter()
        .map(|&k| state.solid_t[k])
        .collect();
    let delta = 1e-4;
    for col in 0..n {
        let (mut tp, mut tm) = (t0.clone(), t0.clone());
        tp[col] += delta;
        tm[col] -= delta;
        let fp = probe_thermal_subsystem(&ctx, &state, opts(), None, Some(&tp))
            .unwrap()
            .f;
        let fm = probe_thermal_subsystem(&ctx, &state, opts(), None, Some(&tm))
            .unwrap()
            .f;
        for row in 0..n {
            let fd = (fp[row] - fm[row]) / (2.0 * delta);
            let an = probe.j[row][col];
            let scale = probe.j[row].iter().fold(1.0_f64, |m, v| m.max(v.abs()));
            assert!(
                (fd - an).abs() <= 1e-6 * scale,
                "J[{row}][{col}] analytic {an} vs FD {fd}"
            );
        }
    }
}

/* ============================ E. Validation =============================== */

fn base_with(solids: Value, conductors: Value) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
            { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
        "solidNodes": solids,
        "conductors": conductors
    })
}

fn issues(v: Value) -> Vec<String> {
    validate_network(&cfg(v))
}

#[test]
fn validation_names_each_missing_or_inconsistent_field() {
    let solids = json!([
        { "id": "a", "type": "solid", "temperature": 300 },
        { "id": "b", "type": "ambient", "temperature": 300,
          "phaseChange": { "meltingTemperature": 300, "latentHeat": 1e5, "meltingRange": 0 } }
    ]);
    let mut hp = screen_pipe();
    hp["kind"] = json!("heatPipe");
    hp.as_object_mut().unwrap().remove("meshNumber");
    hp["wickThickness"] = json!(0.01);
    let conductors = json!([
        { "id": "hp", "from": "a", "to": "b", "type": hp },
        { "id": "te", "from": "a", "to": "b", "type": {
            "kind": "thermoelectric", "seebeck": 0.05, "imax": 6, "current": 1,
            "currentSchedule": [[0, 0], [1, 1]] } },
        { "id": "te2", "from": "a", "to": "d1", "type": {
            "kind": "thermoelectric", "seebeck": 0.05, "resistance": 2, "conductance": 0.5, "current": 1 } }
    ]);
    let got = issues(base_with(solids, conductors));
    for want in [
        "Conductor hp meshNumber is required for wick type screen",
        "Conductor hp wallThickness plus wickThickness must leave a vapor core inside outerDiameter",
        "Conductor te thermoelectric needs either seebeck, resistance and conductance, or imax, vmax, deltaTmax and ratedHotTemperature",
        "Conductor te: currentSchedule is only supported in transient mode (a time-varying current has no steady-state meaning)",
        "Conductor te2 thermoelectric endpoints must be solid or ambient nodes",
        "Ambient node b cannot have a phaseChange",
        "Solid node b phaseChange meltingRange must be a positive finite number",
    ] {
        assert!(
            got.iter().any(|e| e == want),
            "missing {want:?} in {got:#?}"
        );
    }
}

#[test]
fn screen_porosity_follows_chi() {
    // ε = 1 − 1.05 π N d / 4 for a 100-mesh, 0.08 mm wire screen.
    let eps = WickModel::screen_porosity(3937.0, 8e-5);
    assert!((eps - (1.0 - 1.05 * std::f64::consts::PI * 3937.0 * 8e-5 / 4.0)).abs() < 1e-15);
    assert!((eps - 0.7403).abs() < 5e-5);
}
