//! Fast tier: incompressible-backend smoke tests against spot values of
//! native CoolProp 7.2.0 (INCOMP code and data identical to a3c74302;
//! values printed by `AbstractState("INCOMP", …)`), and the rejection of
//! states outside the fits.  The full comparison is
//! `tests/incomp_reference.rs` (scientific tier), which also states why
//! entropy is compared at 1e-11 and everything else at 1e-12.

use openflume_heos::{
    FractionBasis, HeosError, IncompError, IncompFluid, incomp_catalogue, parse_incomp_name,
};

fn close(got: f64, want: f64, tol: f64) -> bool {
    (got - want).abs() <= tol * want.abs()
}

#[test]
fn meg_30_percent_matches_coolprop_at_300_k() {
    let f = IncompFluid::by_name("INCOMP::MEG-30%").unwrap();
    let (p, t) = (101325.0, 300.0);
    let pr = f.props(p, t).unwrap();
    let cases = [
        ("density", pr.density, 1035.12869085124, 1e-12),
        ("cp", pr.cp, 3738.187267670472, 1e-12),
        ("enthalpy", pr.enthalpy, 25537.354673024212, 1e-12),
        (
            "internal energy",
            pr.internal_energy,
            25439.46829339283,
            1e-12,
        ),
        ("entropy", pr.entropy, 86.11051905577187, 1e-11),
        (
            "viscosity",
            pr.viscosity.unwrap(),
            0.0017821145866597859,
            1e-12,
        ),
        (
            "conductivity",
            pr.conductivity.unwrap(),
            0.47120831602451035,
            1e-12,
        ),
    ];
    for (what, got, want, tol) in cases {
        assert!(close(got, want, tol), "{what}: {got} vs CoolProp {want}");
    }
    let d = f.density_partials(p, t).unwrap();
    assert!(close(d.d_dt, -0.4452269853368597, 1e-12));
    assert_eq!(d.d_dp, 0.0);
    let h = f.enthalpy_partials(p, t).unwrap();
    assert!(close(h.d_dp, 0.0008414072102465814, 1e-12));
    let tf = f.freezing_temperature(101325.0).unwrap();
    assert!(close(tf, 258.57422213921586, 1e-12));
    assert_eq!(f.min_temperature(101325.0), tf);
    let t_back = f.temperature_from_ph(p, pr.enthalpy).unwrap();
    assert!((t_back - t).abs() < 1e-9);
    assert_eq!(f.basis(), FractionBasis::Mass);
}

#[test]
fn volume_based_solution_and_pure_fluid_spot_values() {
    // AEG is volume-based: "AEG-30%" is a 30 % volume fraction in CoolProp.
    let aeg = IncompFluid::by_name("INCOMP::AEG-30%").unwrap();
    assert_eq!(aeg.basis(), FractionBasis::Volume);
    assert!(close(
        aeg.density(101325.0, 300.0).unwrap(),
        1042.5679836182378,
        1e-12
    ));
    let t66 = IncompFluid::by_name("INCOMP::T66").unwrap();
    assert!(close(
        t66.saturation_pressure(500.0).unwrap(),
        4942.095529856152,
        1e-12
    ));
    assert!(matches!(
        t66.freezing_temperature(1e6),
        Err(IncompError::NoModel { .. })
    ));
}

#[test]
fn states_outside_the_fits_are_rejected() {
    let f = IncompFluid::by_name("INCOMP::MEG-30%").unwrap();
    assert!(matches!(
        f.density(101325.0, 500.0),
        Err(IncompError::TemperatureOutOfRange { t_max: 373.15, .. })
    ));
    // Above Tmin (173.15 K) but below the freezing point of a 30 % solution.
    assert!(matches!(
        f.cp(101325.0, 250.0),
        Err(IncompError::BelowFreezingPoint { .. })
    ));
    assert!(matches!(
        f.enthalpy(-1.0, 300.0),
        Err(IncompError::InvalidPressure(_))
    ));
    assert!(matches!(
        f.enthalpy(101325.0, f64::NAN),
        Err(IncompError::InvalidTemperature(_))
    ));
    assert!(matches!(
        f.temperature_from_ph(101325.0, 1e7),
        Err(IncompError::InversionOutOfRange { .. })
    ));
    // T66 above TminPsat: the liquid needs p ≥ psat(T).
    let t66 = IncompFluid::by_name("INCOMP::T66").unwrap();
    assert!(matches!(
        t66.density(1000.0, 500.0),
        Err(IncompError::BelowSaturationPressure { .. })
    ));
    assert!(t66.density(1e5, 500.0).is_ok());
    // Errors convert into the crate-wide kinds.
    let e: HeosError = f.density(101325.0, 500.0).unwrap_err().into();
    assert!(matches!(e, HeosError::OutOfRange(_)));
}

#[test]
fn names_and_catalogue() {
    assert_eq!(
        parse_incomp_name("INCOMP::MPG[0.4]").unwrap(),
        ("MPG", Some(0.4))
    );
    let cat = incomp_catalogue();
    // ZAC is Zitrec AC.
    for name in [
        "MEG", "MPG", "MEA", "MMA", "MKC", "MNA", "AEG", "APG", "ZAC",
    ] {
        assert!(cat.iter().any(|e| e.name == name), "{name}");
    }
    for name in [
        "T66", "T72", "TVP1", "DowQ", "DowJ", "XLT", "HFE", "PNF", "DSF", "HC10",
    ] {
        let e = cat.iter().find(|e| e.name == name).unwrap();
        assert_eq!(e.basis, FractionBasis::Pure, "{name}");
    }
}
