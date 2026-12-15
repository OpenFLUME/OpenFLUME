//! Port of `fluidCapabilities.test.ts` plus the analytic-model cases the
//! TypeScript suite covers through `FluidModel` consumers.
//!
//! Every fluid model declares what the solver may assume about it, so the
//! solver's formulation decisions (energy unknown, dome possible) dispatch on
//! the declaration rather than on the type.

use openflume_core::dual::variable;
use openflume_core::fluids::{
    ANALYTIC_FLUID_CAPABILITIES, ExpandableLiquid, FluidError, FluidModel, FluidModelExt,
    FluidPhase, IdealGas, IncompressibleLiquid, REAL_FLUID_CAPABILITIES, RealFluid,
    create_fluid_model,
};
use openflume_core::schema::{FluidModelKind, FluidParamValue, FluidPreset};

#[test]
fn analytic_closures_carry_t_as_the_state_and_never_flash() {
    let models: Vec<Box<dyn FluidModel>> = vec![
        Box::new(IncompressibleLiquid::new(1000.0, 1e-3, 4180.0)),
        Box::new(IdealGas::new(287.0, 1.4, 1.8e-5, 1005.0)),
        Box::new(ExpandableLiquid::new(1000.0, 4.5e-10, 293.0, 1e-3, 4180.0)),
    ];
    for m in &models {
        assert_eq!(m.capabilities(), ANALYTIC_FLUID_CAPABILITIES);
        assert!(m.metadata().name.is_none());
    }
}

#[test]
fn the_eos_backed_model_declares_an_enthalpy_state_with_a_dome() {
    // The declaration itself is pinned so the adapter cannot drift from the
    // TypeScript contract `{ twoPhase: true, enthalpyState: true }`.
    assert_eq!(
        (
            REAL_FLUID_CAPABILITIES.two_phase,
            REAL_FLUID_CAPABILITIES.enthalpy_state
        ),
        (true, true)
    );
}

#[test]
fn the_coolprop_backed_model_declares_an_enthalpy_state_with_a_dome() {
    let n2: Box<dyn FluidModel> = Box::new(RealFluid::new("Nitrogen").unwrap());
    assert_eq!(n2.capabilities(), REAL_FLUID_CAPABILITIES);
    assert!(n2.capabilities().two_phase && n2.capabilities().enthalpy_state);
    assert!(n2.metadata().name.is_some());
}

#[test]
fn analytic_models_have_no_saturation_curve() {
    let water = IncompressibleLiquid::water();
    assert!(matches!(
        water.saturation_temperature(1e5),
        Err(FluidError::Unsupported(_))
    ));
    assert!(matches!(
        water.enthalpy_pq(1e5, 0.5),
        Err(FluidError::Unsupported(_))
    ));
    assert_eq!(water.rho_sat_liquid(1e5).unwrap(), 998.0);
    assert_eq!(water.critical_pressure(), f64::INFINITY);
    let air = IdealGas::air();
    assert!(air.rho_sat_liquid(1e5).is_err());
    assert_eq!(air.rho_sat_vapor(1e5).unwrap(), 1e5 / (287.0 * 300.0));
}

#[test]
fn ideal_gas_state_ph_and_derivatives_are_consistent() {
    let air = IdealGas::air();
    let (p, t) = (3e5, 400.0);
    let h = air.enthalpy_pt(p, t).unwrap();
    let st = air.state_ph(p, h).unwrap();
    assert_eq!(st.phase, FluidPhase::Vapor);
    assert_eq!(st.t, h / 1005.0);
    assert_eq!(st.rho, p / (287.0 * st.t));
    assert_eq!(st.quality, None);
    assert_eq!(
        air.internal_energy_ph(p, h).unwrap(),
        (1005.0 - 287.0) * st.t
    );
    let back = air
        .enthalpy_from_internal_energy(p, air.internal_energy_ph(p, h).unwrap())
        .unwrap();
    assert!((back - h).abs() < 1e-6 * h);

    // statePHDual chain rule: ρ = P/(R·h/cp) → ∂ρ/∂P = 1/(R T), ∂ρ/∂h = −ρ/(T cp)
    assert!(air.capabilities().derivatives_ph);
    let sd = air.state_ph_dual(variable(p), variable(h)).unwrap();
    assert_eq!(sd.rho.v, st.rho);
    let want = 1.0 / (287.0 * st.t) - st.rho / (st.t * 1005.0);
    assert!((sd.rho.d - want).abs() < 1e-12);
    assert_eq!(sd.mu.d, 0.0);
    assert_eq!(sd.cp, None);
    assert!((sd.t.d - 1.0 / 1005.0).abs() < 1e-15);
}

#[test]
fn dual_pt_properties_carry_the_pressure_derivative() {
    let air = IdealGas::air();
    assert!(air.capabilities().dual_pt);
    let d = air
        .state_pt_dual(variable(2e5), 350.0)
        .map(|s| s.rho)
        .unwrap();
    assert_eq!(d.v, 2e5 / (287.0 * 350.0));
    assert_eq!(d.d, 1.0 / (287.0 * 350.0));
    let w = IncompressibleLiquid::water();
    let d = w
        .state_pt_dual(variable(2e5), 300.0)
        .map(|s| s.rho)
        .unwrap();
    assert_eq!((d.v, d.d), (998.0, 0.0));
    let e = ExpandableLiquid::water_expandable();
    let d = e
        .state_pt_dual(variable(2e5), 300.0)
        .map(|s| s.rho)
        .unwrap();
    assert_eq!(d.d, 0.0);
    assert_eq!(d.v, 998.0 * (1.0 - 2.07e-4 * (300.0 - 293.0)));
}

#[test]
fn expandable_liquid_density_derivative_matches_finite_difference() {
    let f = ExpandableLiquid::water_expandable();
    let h = f.enthalpy_pt(1e5, 310.0).unwrap();
    let d = f.derivatives_ph(1e5, h).unwrap();
    let dh = 1.0;
    let fd =
        (f.state_ph(1e5, h + dh).unwrap().rho - f.state_ph(1e5, h - dh).unwrap().rho) / (2.0 * dh);
    assert!((d.drho_dh_p - fd).abs() < 1e-9);
}

#[test]
fn create_fluid_model_applies_presets_params_and_defaults() {
    let m = create_fluid_model(
        FluidModelKind::Incompressible,
        Some(FluidPreset::Water),
        None,
    )
    .unwrap();
    assert_eq!(m.density(1e5, 300.0).unwrap(), 998.0);
    let m = create_fluid_model(FluidModelKind::Incompressible, None, None).unwrap();
    assert_eq!(m.density(1e5, 300.0).unwrap(), 1000.0);
    assert_eq!(m.viscosity(1e5, 300.0).unwrap(), 1e-3);
    assert_eq!(m.cp(1e5, 300.0).unwrap(), 4182.0);

    let air = create_fluid_model(FluidModelKind::IdealGas, Some(FluidPreset::Air), None).unwrap();
    assert_eq!((air.gas_constant(), air.gamma()), (Some(287.0), Some(1.4)));
    let mut p = indexmap::IndexMap::new();
    p.insert("R".to_string(), FluidParamValue::Number(189.0));
    p.insert("gamma".to_string(), FluidParamValue::Number(1.3));
    let co2 = create_fluid_model(FluidModelKind::IdealGas, None, Some(&p)).unwrap();
    assert_eq!((co2.gas_constant(), co2.gamma()), (Some(189.0), Some(1.3)));
    let ig = co2.as_any().downcast_ref::<IdealGas>().unwrap();
    assert_eq!(ig.mu, 1.8e-5);

    let exp = create_fluid_model(FluidModelKind::ExpandableLiquid, None, None).unwrap();
    assert_eq!(exp.density(1e5, 293.0).unwrap(), 998.0);
}

#[test]
fn real_fluid_requires_a_catalogue_name() {
    let mut p = indexmap::IndexMap::new();
    p.insert(
        "fluidName".to_string(),
        FluidParamValue::Text("Unobtanium".into()),
    );
    let err = create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap_err();
    assert!(matches!(err, FluidError::UnknownFluid { .. }));
    assert!(
        err.to_string()
            .contains("Unsupported real fluid \"Unobtanium\"")
    );
    p.insert("fluidName".to_string(), FluidParamValue::Text("N2".into()));
    // An alias resolves to the canonical catalogue name.
    let m = create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap();
    assert_eq!(m.metadata().name.unwrap(), "Nitrogen");
}

#[test]
fn real_fluid_backend_is_selected_by_params_backend_and_defaults_to_tabular() {
    use openflume_core::fluids::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
    let mut p = indexmap::IndexMap::new();
    p.insert("fluidName".to_string(), FluidParamValue::Text("N2".into()));
    let m = create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap();
    assert_eq!(m.metadata().backend, DEFAULT_REAL_FLUID_BACKEND);
    // Tabular since 0.5.0 (project decision; accuracy basis in
    // docs/dev/tabular-backend.md and tests/tabular_vs_heos.rs).
    assert_eq!(DEFAULT_REAL_FLUID_BACKEND, PropertyBackend::Tabular);
    p.insert("backend".to_string(), FluidParamValue::Text("heos".into()));
    let m = create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap();
    assert_eq!(m.metadata().backend, PropertyBackend::Heos);
    p.insert(
        "backend".to_string(),
        FluidParamValue::Text("tabular".into()),
    );
    let m = create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap();
    assert_eq!(m.metadata().backend, PropertyBackend::Tabular);
    assert_eq!(m.metadata().name.unwrap(), "Nitrogen");
    for bad in ["tabular-typo", "Tabular", "HEOS", "analytic", "incomp"] {
        p.insert("backend".to_string(), FluidParamValue::Text(bad.into()));
        let err = create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap_err();
        assert!(
            matches!(err, FluidError::UnknownBackend { .. }),
            "{bad}: {err}"
        );
        assert!(err.to_string().contains("\"heos\""), "{err}");
        assert!(err.to_string().contains("\"tabular\""), "{err}");
    }
    assert_eq!(
        create_fluid_model(FluidModelKind::IdealGas, None, None)
            .unwrap()
            .metadata()
            .backend,
        PropertyBackend::Analytic
    );
}

/// The tabular backend answers like HEOS (to its stated interpolation error,
/// `docs/dev/tabular-backend.md`: T, ρ ≤ 1e-7 relative outside the
/// critical band), and records how each update was served in the solver
/// diagnostics; the HEOS backend records nothing there.
#[test]
fn tabular_backend_matches_heos_and_counts_its_lookups() {
    use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
    use openflume_core::fluids::{FluidModelExt, PropertyBackend};
    let model = |backend: &str| {
        let mut p = indexmap::IndexMap::new();
        p.insert(
            "fluidName".to_string(),
            FluidParamValue::Text("Nitrogen".into()),
        );
        p.insert("backend".to_string(), FluidParamValue::Text(backend.into()));
        create_fluid_model(FluidModelKind::RealFluid, None, Some(&p)).unwrap()
    };
    let (heos, tab) = (model("heos"), model("tabular"));
    assert_eq!(tab.metadata().backend, PropertyBackend::Tabular);
    assert_eq!(tab.critical_pressure(), heos.critical_pressure());
    reset_solver_diagnostics();
    // Subcooled liquid, superheated vapour, supercritical gas.
    for (p, t) in [(1e6, 90.0), (1e5, 300.0), (6e6, 200.0)] {
        let h = heos.enthalpy_pt(p, t).unwrap();
        let (a, b) = (heos.state_ph(p, h).unwrap(), tab.state_ph(p, h).unwrap());
        assert!((a.t - b.t).abs() <= 1e-7 * a.t, "T at {p} Pa, {t} K");
        assert!(
            (a.rho - b.rho).abs() <= 1e-7 * a.rho,
            "rho at {p} Pa, {t} K"
        );
    }
    let d = get_solver_diagnostics().tabular;
    assert!(d.table_hits >= 3, "{d:?}");
    assert_eq!(d.lookups(), d.table_hits + d.fallbacks());
    reset_solver_diagnostics();
    heos.state_ph(1e6, 0.0).unwrap();
    assert!(get_solver_diagnostics().tabular.is_empty());
}

/// HEOS finding: Helium's conductivity correlation answers NaN (no error) in
/// part of the dense gas, e.g. 344 kPa, 5.78 K — CoolProp 7.2.0 does the same
/// (`AbstractState.conductivity()` = nan there), so it is the model, not the
/// port.  Core turns it into a typed failure: no NaN leaves the fluid model,
/// on either backend.
#[test]
fn helium_nan_conductivity_is_a_typed_failure_not_a_value() {
    use openflume_core::fluids::ReportingProperty;
    let (p, t) = (344e3, 5.78);
    let raw = {
        let mut s = openflume_heos::HeosState::by_name("Helium").unwrap();
        s.update(openflume_heos::InputPair::PT, p, t).unwrap();
        s.conductivity().unwrap()
    };
    assert!(
        raw.is_nan(),
        "HEOS now answers k = {raw}: revisit this test"
    );
    for backend in ["heos", "tabular"] {
        let mut prm = indexmap::IndexMap::new();
        prm.insert(
            "fluidName".to_string(),
            FluidParamValue::Text("Helium".into()),
        );
        prm.insert("backend".to_string(), FluidParamValue::Text(backend.into()));
        let he = create_fluid_model(FluidModelKind::RealFluid, None, Some(&prm)).unwrap();
        let err = he
            .reporting_pt(p, t, ReportingProperty::ThermalConductivity)
            .unwrap_err();
        assert!(matches!(err, FluidError::Property(_)), "{backend}: {err}");
        assert_eq!(he.transport_pt(p, t).unwrap().k, 0.0, "{backend}");
        let h = he.state_pt(p, t).unwrap().h;
        let st = he.state_ph(p, h).unwrap();
        assert!(st.k.is_none_or(f64::is_finite), "{backend}: k = {:?}", st.k);
        let fresh = he.fresh_state_ph(p, h).unwrap();
        assert!(
            fresh.k.is_none_or(f64::is_finite),
            "{backend}: fresh k = {:?}",
            fresh.k
        );
        let rep = he.reporting_ph(p, h);
        assert!(
            rep.thermal_conductivity.is_none_or(f64::is_finite),
            "{backend}: reporting k = {:?}",
            rep.thermal_conductivity
        );
    }
}
