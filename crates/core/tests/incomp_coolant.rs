//! `model: "incompCoolant"` — CoolProp `INCOMP` liquids through the
//! `FluidModel` state API (`fluids::incompressible`).
//!
//! References: `openflume_heos::IncompFluid` evaluated directly (itself
//! verified against CoolProp 7.2.0 to ≤ 5e-15 relative,
//! `crates/heos/tests/incomp_reference.rs`), and central finite differences
//! of `state_ph` for the analytic `(P, h)` partials.

use indexmap::IndexMap;
use openflume_core::config::decode_network_config;
use openflume_core::dual::variable;
use openflume_core::fluids::{
    FLUID_CATALOGUE, FluidError, FluidModel, FluidModelExt, FluidPhase, INCOMP_FLUID_CAPABILITIES,
    IncompCoolant, PropertyBackend, ReportingProperty, create_fluid_model,
    create_fluid_model_from_spec,
};
use openflume_core::schema::{FLUID_MODELS, FluidModelKind, FluidParamValue, FluidSpec};
use openflume_core::text::{parse_text, serialize_text};
use openflume_heos::{IncompError, IncompFluid};
use serde_json::json;

fn params(name: &str, x: Option<f64>) -> IndexMap<String, FluidParamValue> {
    let mut p = IndexMap::new();
    p.insert("fluidName".into(), FluidParamValue::Text(name.into()));
    if let Some(x) = x {
        p.insert("concentration".into(), FluidParamValue::Number(x));
    }
    p
}

fn mpg40() -> IncompCoolant {
    IncompCoolant::new("MPG", Some(0.4)).unwrap()
}

#[test]
fn spec_builds_an_enthalpy_state_bounded_single_phase_model() {
    let f = create_fluid_model(
        FluidModelKind::IncompCoolant,
        None,
        Some(&params("INCOMP::MPG", Some(0.4))),
    )
    .unwrap();
    assert_eq!(f.capabilities(), INCOMP_FLUID_CAPABILITIES);
    let c = f.capabilities();
    assert!(c.enthalpy_state && c.bounded && !c.two_phase && !c.saturation);
    let m = f.metadata();
    assert_eq!(m.name, Some("INCOMP::MPG[0.4]"));
    assert_eq!(m.backend, PropertyBackend::Incomp);
    assert!(m.ideal_gas.is_none());
    assert_eq!(m.critical_pressure, f64::INFINITY);
    assert!(f.limits().is_some());
}

/// The solver's global P–h strategy is chosen from the spec kind before a
/// model exists (`FluidModelKind::enthalpy_state`); it must agree with the
/// capability of the model each kind builds.
#[test]
fn kind_level_enthalpy_state_matches_the_built_model() {
    for kind in FLUID_MODELS {
        if kind == FluidModelKind::RealMixture {
            // A mixture is built from its named component fluids, never
            // alone; its adapter carries these capabilities.
            assert_eq!(
                kind.enthalpy_state(),
                openflume_core::fluids::MIXTURE_FLUID_CAPABILITIES.enthalpy_state
            );
            continue;
        }
        let p = match kind {
            FluidModelKind::RealFluid => Some({
                let mut p = IndexMap::new();
                p.insert("fluidName".into(), FluidParamValue::Text("Water".into()));
                p
            }),
            FluidModelKind::IncompCoolant => Some(params("MEG", Some(0.3))),
            _ => None,
        };
        let f = create_fluid_model(kind, None, p.as_ref()).unwrap();
        assert_eq!(
            kind.enthalpy_state(),
            f.capabilities().enthalpy_state,
            "{}",
            kind.as_str()
        );
    }
}

/// Values equal `IncompFluid` evaluated directly (same code path: exact).
#[test]
fn pt_and_ph_states_equal_the_library_fluid() {
    let f = mpg40();
    let lib = IncompFluid::new("MPG", Some(0.4)).unwrap();
    for (p, t) in [(1.5e5, 260.0), (2e5, 300.0), (5e5, 350.0), (1e6, 373.0)] {
        let r = lib.props(p, t).unwrap();
        let s = f.state_pt(p, t).unwrap();
        assert_eq!(s.rho, r.density);
        assert_eq!(s.h, r.enthalpy);
        assert_eq!(s.u, r.internal_energy);
        assert_eq!(s.cp, r.cp);
        assert_eq!(s.cv, r.cp);
        assert_eq!(s.mu, r.viscosity.unwrap());
        let ph = f.state_ph(p, r.enthalpy).unwrap();
        // T(p, h) round trip: Brent to 1e3 ε (≈ 2e-13 K) in the library.
        assert!((ph.t - t).abs() < 1e-9, "{t} vs {}", ph.t);
        assert_eq!(ph.phase, FluidPhase::Liquid);
        assert_eq!(ph.quality, None);
        assert!((ph.rho / r.density - 1.0).abs() < 1e-12);
        assert_eq!(ph.k.is_some(), r.conductivity.is_some());
        assert!(ph.cp.is_some());
        let u = f.internal_energy_ph(p, r.enthalpy).unwrap();
        assert!((u - r.internal_energy).abs() < 1e-6, "u {u}");
        assert_eq!(f.entropy(p, t).unwrap(), r.entropy);
        assert_eq!(
            f.thermal_conductivity(p, t).unwrap(),
            r.conductivity.unwrap()
        );
        assert!(matches!(
            f.speed_of_sound(p, t),
            Err(FluidError::Unsupported(_))
        ));
        let rep = f.reporting_ph(p, r.enthalpy);
        assert!(rep.entropy.is_some() && rep.speed_of_sound.is_none());
        // T(p, u) and h(p, u) inversions: u = h − p/ρ(T) fixed point, 1e-12 K.
        let tu = f
            .temperature_from_internal_energy(p, r.internal_energy)
            .unwrap();
        assert!((tu - t).abs() < 1e-9, "T(p,u) {tu}");
        let hu = f
            .enthalpy_from_internal_energy(p, r.internal_energy)
            .unwrap();
        assert!((hu - r.enthalpy).abs() < 1e-6, "h(p,u) {hu}");
    }
}

/// `derivatives_ph` against central differences of `state_ph`.
/// Steps: Δh = 10 J/kg (≈ 3 mK), ΔP = 1e4 Pa.  The fits are smooth
/// polynomials, so the truncation error is O(Δ²·f‴) and the comparison
/// holds to 1e-6 relative (absolute floors cover the `∂ρ/∂P` of order 1e-11).
#[test]
fn analytic_ph_partials_match_finite_differences() {
    let fluids = [
        IncompCoolant::new("MPG", Some(0.4)).unwrap(),
        IncompCoolant::new("INCOMP::MEG-30%", None).unwrap(),
        IncompCoolant::new("T66", None).unwrap(),
        IncompCoolant::new("AEG", Some(0.4)).unwrap(),
    ];
    for f in &fluids {
        let lib = f.incomp();
        let t = 0.5 * (lib.min_temperature(3e5) + lib.t_max()) + 0.37;
        let p = 3e5;
        let h = f.enthalpy(p, t).unwrap();
        let d = f.derivatives_ph(p, h).unwrap();
        let (dh, dp) = (10.0, 1e4);
        let st = |p, h| f.state_ph(p, h).unwrap();
        let fd = |a: f64, b: f64, step: f64| (a - b) / (2.0 * step);
        let ok = |a: f64, n: f64, floor: f64| (a - n).abs() <= 1e-6 * a.abs().max(n.abs()) + floor;
        let (hp, hm) = (st(p, h + dh), st(p, h - dh));
        let (pp, pm) = (st(p + dp, h), st(p - dp, h));
        let name = f.canonical_name();
        assert!(ok(d.dt_dh_p, fd(hp.t, hm.t, dh), 1e-15), "{name} dT/dh");
        assert!(
            ok(d.drho_dh_p, fd(hp.rho, hm.rho, dh), 1e-12),
            "{name} drho/dh"
        );
        assert!(ok(d.dt_dp_h, fd(pp.t, pm.t, dp), 1e-15), "{name} dT/dp");
        assert!(
            ok(d.drho_dp_h, fd(pp.rho, pm.rho, dp), 1e-14),
            "{name} drho/dp"
        );
        // cp partials are not published: frozen cp in the dual state.
        assert_eq!((d.dcp_dp_h, d.dcp_dh_p), (None, None));
        assert_eq!(d.phase, FluidPhase::Liquid);

        let dual = f
            .state_ph_dual(openflume_core::dual::constant(p), variable(h))
            .unwrap();
        assert_eq!(dual.t.d, d.dt_dh_p);
        assert_eq!(dual.rho.d, d.drho_dh_p);
        assert_eq!(dual.mu.d, 0.0);
        assert_eq!(dual.cp.unwrap().d, 0.0);
    }
}

/// At fixed T the fits do not depend on p: the frozen-T duals are exact zeros.
#[test]
fn frozen_t_duals_are_exact_zeros() {
    let f = mpg40();
    let d = f.state_pt_dual(variable(2e5), 300.0).unwrap();
    assert_eq!(d.rho.v, f.density(2e5, 300.0).unwrap());
    assert_eq!((d.rho.d, d.mu.d), (0.0, 0.0));
}

#[test]
fn states_outside_the_fits_are_errors_not_extrapolations() {
    let f = mpg40();
    let freeze = f.incomp().freezing_temperature(2e5).unwrap();
    assert!(f.state_pt(2e5, freeze - 0.5).is_err());
    assert!(f.state_pt(2e5, f.incomp().t_max() + 1.0).is_err());
    // Pure INCOMP water has a vapour-pressure fit: 1 bar at 400 K boils.
    let w = IncompCoolant::new("Water", None).unwrap();
    let psat = w.saturation_pressure(400.0).unwrap();
    assert!(psat > 1e5);
    assert!(w.state_pt(1e5, 400.0).is_err());
    assert!(w.state_pt(psat * 1.01, 400.0).is_ok());
    // No vapour-pressure fit: Unsupported, not a number.
    assert!(matches!(
        f.saturation_pressure(300.0),
        Err(FluidError::Unsupported(_))
    ));
    assert!(matches!(f.saturation(1e5), Err(FluidError::Unsupported(_))));
    assert!(
        f.reporting_pt(2e5, 200.0, ReportingProperty::Entropy)
            .is_err()
    );
}

#[test]
fn clamps_return_states_the_fits_accept() {
    let f = mpg40();
    let (p, t_lo, t_hi) = (2e5, f.incomp().min_temperature(2e5), f.incomp().t_max());
    let h_lo = f.enthalpy(p, t_lo).unwrap();
    let h_hi = f.enthalpy(p, t_hi).unwrap();
    // h below the freezing point and above Tmax land on the box edges.
    assert_eq!(f.clamp_to_valid_ph(p, h_lo - 1e4), (p, h_lo));
    let (cp_, ch) = f.clamp_to_valid_ph(p, h_hi + 1e4);
    assert_eq!(cp_, p);
    assert!((ch - h_hi).abs() <= 1e-9 * h_hi.abs());
    // Interior states pass through untouched.
    let h_mid = f.enthalpy(p, 300.0).unwrap();
    assert_eq!(f.clamp_to_valid_ph(p, h_mid), (p, h_mid));
    assert!(f.state_ph(cp_, ch).is_ok());

    // Water at 1 bar with an h of ~400 K: p is lifted to p_sat(T(p, h)).
    let w = IncompCoolant::new("Water", None).unwrap();
    let h = w.enthalpy(5e5, 400.0).unwrap();
    let (pc, hc) = w.clamp_to_valid_ph(1e5, h);
    assert_eq!(hc, h);
    assert!(pc > 1e5);
    let st = w.state_ph(pc, hc).unwrap();
    assert!((st.t - 400.0).abs() < 0.1, "{}", st.t);
    let (pc, tc) = w.clamp_to_valid_pt(1e5, 400.0);
    assert_eq!(tc, 400.0);
    assert!(w.state_pt(pc, tc).is_ok());
}

#[test]
fn concentration_rules_are_typed_errors() {
    let e = |name: &str, x: Option<f64>| IncompCoolant::new(name, x).unwrap_err();
    assert!(matches!(
        e("MPG", None),
        FluidError::Incomp(IncompError::MissingConcentration { .. })
    ));
    assert!(matches!(
        e("T66", Some(0.5)),
        FluidError::Incomp(IncompError::UnexpectedConcentration { .. })
    ));
    assert!(matches!(
        e("MPG", Some(0.9)),
        FluidError::Incomp(IncompError::ConcentrationOutOfRange { .. })
    ));
    assert!(matches!(
        e("MPG-40%", Some(0.4)),
        FluidError::Incomp(IncompError::InvalidName { .. })
    ));
    assert!(matches!(
        e("Glycol", None),
        FluidError::Incomp(IncompError::UnknownFluid(_))
    ));
    // Every CoolProp spelling canonicalises to the same name.
    for s in ["MPG[0.4]", "INCOMP::MPG-40%", "INCOMP::MPG[0.4]"] {
        assert_eq!(
            IncompCoolant::new(s, None).unwrap().canonical_name(),
            "INCOMP::MPG[0.4]"
        );
    }
    assert_eq!(
        IncompCoolant::new("INCOMP::T66", None)
            .unwrap()
            .canonical_name(),
        "INCOMP::T66"
    );
}

#[test]
fn incomp_names_do_not_collide_with_heos_fluids_used_as_real_fluids() {
    // "Water" is both a HEOS fluid and an INCOMP pure fluid; the model kind,
    // not the name, selects the backend.
    assert!(FLUID_CATALOGUE.iter().any(|e| e.name == "Water"));
    let spec = FluidSpec {
        model: FluidModelKind::IncompCoolant,
        preset: None,
        params: Some(params("Water", None)),
    };
    let f = create_fluid_model_from_spec(&spec).unwrap();
    assert_eq!(f.metadata().backend, PropertyBackend::Incomp);
}

/// A shipped example with its fluid swapped for an `incompCoolant` spec.
fn network_json() -> serde_json::Value {
    let parsed = parse_text(include_str!(
        "../../../examples/sanity-orifice-hand-calc.fn"
    ));
    let mut v = serde_json::to_value(parsed.config.unwrap()).unwrap();
    v["fluid"] =
        json!({"model": "incompCoolant", "params": {"fluidName": "MPG", "concentration": 0.4}});
    v
}

#[test]
fn spec_round_trips_through_json_and_fn_text() {
    let v = network_json();
    let cfg = decode_network_config(&v).unwrap();
    assert_eq!(cfg.fluid.model, FluidModelKind::IncompCoolant);
    let back = serde_json::to_value(&cfg).unwrap();
    assert_eq!(
        back["fluid"],
        json!({"model": "incompCoolant", "params": {"fluidName": "MPG", "concentration": 0.4}})
    );
    let text = serialize_text(&cfg);
    assert!(
        text.contains(
            r#"fluid: {"model":"incompCoolant","params":{"fluidName":"MPG","concentration":0.4}}"#
        ),
        "{text}"
    );
    let parsed = parse_text(&text);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(parsed.config.unwrap().fluid, cfg.fluid);
}

#[test]
fn unknown_spec_fields_are_rejected_by_the_decoder() {
    let mut v = network_json();
    v["fluid"]["concentrationBasis"] = json!("mass");
    assert!(decode_network_config(&v).is_err());
    v["fluid"] = json!({"model": "incompCoolantt"});
    assert!(decode_network_config(&v).is_err());
}
