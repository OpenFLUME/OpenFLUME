//! API contract: catalogue, name resolution, thread-safety and the error
//! kinds OpenFLUME's real-fluid layer relies on.

use openflume_heos::Fluid;
use openflume_heos::{
    HeosError, HeosState, InputPair, Param, Phase, TransportFlag, canonical_name, catalogue,
};
use std::sync::Arc;

#[test]
fn fluid_is_shareable_across_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>() {}
    assert_send_sync::<Fluid>();
    assert_send_sync::<Arc<Fluid>>();
    assert_send::<HeosState>();
    let f = Fluid::by_name("Nitrogen").unwrap();
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let f = f.clone();
            std::thread::spawn(move || {
                let mut s = HeosState::new(f);
                s.update(InputPair::PT, 1e5 * (i + 1) as f64, 300.0)
                    .unwrap();
                s.rhomass()
            })
        })
        .collect();
    for h in handles {
        assert!(h.join().unwrap() > 1.0);
    }
    // Same Arc for repeated lookups (fluids are parsed once).
    assert!(Arc::ptr_eq(&f, &Fluid::by_name("N2").unwrap()));
}

/// The catalogue reproduces OpenFLUME's generated TypeScript catalogue
/// (`reference/typescript_fluid_catalogue.ts.txt`, the `last-typescript` file
/// `src/core/fluids/generated/fluidCatalogue.ts`, probed from coolprop-wasm):
/// names, CAS numbers, purity, aliases and transport flags.
#[test]
fn catalogue_matches_typescript_catalogue() {
    let ts = include_str!("reference/typescript_fluid_catalogue.ts.txt");
    let body = &ts[ts.find("export const FLUID_CATALOGUE").unwrap()..];
    let entries: Vec<&str> = body.split("    name: ").skip(1).collect();
    let cat = catalogue();
    assert_eq!(cat.len(), entries.len());
    let quoted = |s: &str, key: &str| -> String {
        let i = s.find(key).unwrap() + key.len();
        let rest = &s[i..];
        let a = rest.find('"').unwrap() + 1;
        let b = a + rest[a..].find('"').unwrap();
        rest[a..b].to_owned()
    };
    for (e, ts) in cat.iter().zip(entries) {
        let name = &ts[1..1 + ts[1..].find('"').unwrap()];
        assert_eq!(e.name, name);
        assert_eq!(e.cas, quoted(ts, "cas:"), "{name}");
        assert_eq!(e.pure, ts.contains("pure: true"), "{name}");
        let al = &ts[ts.find("aliases: [").unwrap() + 10..];
        let al = &al[..al.find(']').unwrap()];
        let ts_aliases: Vec<&str> = al.split('"').skip(1).step_by(2).collect();
        // The TypeScript generator split CoolProp's comma-joined alias string
        // on every comma, breaking aliases such as "1,2-dichloroethane" into
        // "1" and "2-dichloroethane"; the Rust catalogue keeps them whole.
        assert_eq!(e.aliases.join(","), ts_aliases.join(","), "{name}");
        // "unknown" (no probe state flashed in coolprop-wasm) is only
        // recorded for MethylOleate, whose data do define both models.
        let flag = |key: &str| match quoted(ts, key).as_str() {
            "yes" => Some(TransportFlag::Yes),
            "no" => Some(TransportFlag::No),
            _ => None,
        };
        // CoolProp has no nitrous oxide transport models; this crate adds
        // the NISTIR 8209 ones (`TransportData::nitrous_oxide`).
        let flag = |key: &str| match name {
            "NitrousOxide" => Some(TransportFlag::Yes),
            _ => flag(key),
        };
        if let Some(v) = flag("viscosity:") {
            assert_eq!(e.viscosity, v, "{name} viscosity");
        }
        if let Some(c) = flag("conductivity:") {
            assert_eq!(e.conductivity, c, "{name} conductivity");
        }
    }
}

#[test]
fn names_resolve_like_coolprop() {
    assert_eq!(canonical_name("Nitrogen"), Some("Nitrogen"));
    assert_eq!(canonical_name("N2"), Some("Nitrogen"));
    assert_eq!(canonical_name("nitrogen"), Some("Nitrogen"));
    assert_eq!(canonical_name("R744"), Some("CarbonDioxide"));
    assert_eq!(canonical_name("air"), Some("Air"));
    assert_eq!(canonical_name("NoSuchFluid"), None);
    assert!(matches!(
        Fluid::by_name("NoSuchFluid"),
        Err(HeosError::UnknownFluid(_))
    ));
}

#[test]
fn trivial_parameters() {
    let f = Fluid::by_name("Water").unwrap();
    // Superancillary critical point (CoolProp reports these, not the EOS's
    // reducing state).
    assert!((f.t_critical() - 647.096).abs() < 1e-2);
    assert!((f.p_critical() - 22.064e6).abs() < 1e4);
    assert_eq!(f.molar_mass(), 0.018015268);
    assert!(f.melting_line().is_some());
    assert!(f.has_viscosity_model() && f.has_conductivity_model() && f.has_surface_tension_model());
}

#[test]
fn error_kinds() {
    let mut s = HeosState::by_name("Water").unwrap();
    // Below the melting line.
    let e = s.update(InputPair::PT, 1e8, 260.0).unwrap_err();
    assert!(
        matches!(e, HeosError::Value(ref m) if m.contains("below Tmelt")),
        "{e}"
    );
    // (T, p) exactly on the saturation curve.
    s.update(InputPair::QT, 0.0, 373.0).unwrap();
    let psat = s.p();
    let e = s.update(InputPair::PT, psat, 373.0).unwrap_err();
    assert!(
        matches!(e, HeosError::Saturation(ref m) if m.contains("Saturation pressure")),
        "{e}"
    );
    // Quality outside [0, 1].
    assert!(matches!(
        s.update(InputPair::PQ, 1e5, 1.5),
        Err(HeosError::OutOfRange(_))
    ));
    // Speed of sound is undefined inside the dome; heat capacity is not.
    s.update(InputPair::PQ, 1e5, 0.5).unwrap();
    assert_eq!(s.phase(), Phase::TwoPhase);
    assert!(matches!(s.speed_sound(), Err(HeosError::Value(_))));
    assert!(s.cpmass().is_ok());
    assert!(s.surface_tension().unwrap() > 0.0);
    // Surface tension outside the dome.
    s.update(InputPair::PT, 1e5, 300.0).unwrap();
    assert!(s.surface_tension().is_err());
    // Missing transport model.
    let mut b = HeosState::by_name("1-Butene").unwrap();
    b.update(InputPair::PT, 1e5, 300.0).unwrap();
    assert!(matches!(b.viscosity(), Err(HeosError::NoModel(_))));
    assert!(matches!(b.conductivity(), Err(HeosError::NoModel(_))));
}

#[test]
fn saturation_derivatives_are_consistent() {
    // Clausius-Clapeyron: dp/dT along saturation is the inverse of dT/dp,
    // and agrees with a central difference of the superancillary p(T)
    // to 1e-7 (finite-difference truncation at ΔT = 1e-3 K).
    let mut s = HeosState::by_name("Nitrogen").unwrap();
    s.update(InputPair::QT, 0.0, 100.0).unwrap();
    let dpdt = s.first_saturation_deriv(Param::P, Param::T).unwrap();
    let dtdp = s.first_saturation_deriv(Param::T, Param::P).unwrap();
    assert!((dpdt * dtdp - 1.0).abs() < 1e-14);
    let mut p = |t: f64| {
        s.update(InputPair::QT, 0.0, t).unwrap();
        s.p()
    };
    let fd = (p(100.001) - p(99.999)) / 0.002;
    assert!((fd / dpdt - 1.0).abs() < 1e-7, "{fd} vs {dpdt}");
}
