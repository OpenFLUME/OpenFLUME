//! Port of `src/ui/tests/units.test.ts`.

use openflume_app::state::units::*;

#[test]
fn round_trips_to_si_from_si_for_every_unit_of_every_quantity() {
    for kind in ALL_QUANTITIES {
        for unit in units(kind) {
            for v in [0.0, 1.0, -1.0, 1e3, 1e-3, 123.456, -987.654] {
                let back = unit.from_si(unit.to_si(v));
                assert!(
                    (back - v).abs() <= v.abs() * 1e-10 + 1e-12,
                    "{kind:?} {} {v}: {back}",
                    unit.id
                );
            }
        }
    }
}

#[test]
fn known_value_spot_checks() {
    use QuantityKind::*;
    let bar_to_psi = convert_from_si(Pressure, convert_to_si(Pressure, 1.0, "bar"), "psi");
    assert!((bar_to_psi - 14.503774).abs() < 1e-4);
    let kpa_to_atm = convert_from_si(Pressure, convert_to_si(Pressure, 100.0, "kPa"), "atm");
    assert!((kpa_to_atm - 0.986923).abs() < 1e-6);
    assert_eq!(convert_to_si(Temperature, 0.0, "C"), 273.15);
    assert_eq!(convert_from_si(Temperature, 273.15, "C"), 0.0);
    assert!((convert_to_si(Temperature, 212.0, "F") - 373.15).abs() < 5e-7);
    assert!((convert_to_si(Temperature, 491.67, "R") - 273.15).abs() < 5e-5);
    assert!((convert_from_si(Temperature, 273.15, "R") - 491.67).abs() < 5e-3);
    assert!((convert_to_si(VolumetricFlow, 1.0, "gpm(US)") - 6.30902e-5).abs() < 5e-9);
    assert_eq!(convert_to_si(MassFlow, 1.0, "lbm/s"), 0.45359237);
    let btu_to_w = convert_to_si(Power, 1.0, "BTU/s");
    assert!((btu_to_w - 1055.06).abs() / 1055.06 < 1e-4);
    assert!((convert_to_si(ThermalConductivity, 1.0, "BTU/(hr·ft·°F)") - 1.730734666).abs() < 5e-7);
    assert!(
        (convert_from_si(ThermalConductivity, 1.730734666, "BTU/(hr·ft·°F)") - 1.0).abs() < 5e-7
    );
    assert!(
        (convert_to_si(HeatTransferCoeff, 1.0, "BTU/(hr·ft²·°F)") - 5.678263337).abs() < 5e-7
    );
    assert!(
        (convert_from_si(HeatTransferCoeff, 5.678263337, "BTU/(hr·ft²·°F)") - 1.0).abs() < 5e-7
    );
    assert!((convert_to_si(SpecificHeat, 1.0, "BTU/(lbm·°F)") - 4186.8).abs() < 5e-7);
    assert!((convert_from_si(SpecificHeat, 4186.8, "BTU/(lbm·°F)") - 1.0).abs() < 5e-10);
    assert_eq!(convert_to_si(SpecificHeat, 1.0, "kJ/(kg·K)"), 1000.0);
    assert_eq!(convert_from_si(SpecificHeat, 385.0, "J/(kg·K)"), 385.0);
}

#[test]
fn preset_completeness_every_kind_mapped_in_all_three_presets() {
    for preset in [si_preset(), metric_preset(), us_preset()] {
        for kind in ALL_QUANTITIES {
            assert!(
                units(kind).iter().any(|u| u.id == preset.get(kind)),
                "{kind:?} -> {}",
                preset.get(kind)
            );
        }
    }
}

#[test]
fn preset_names_resolve_and_are_recognised() {
    assert_eq!(preset_by_name("SI"), Some(si_preset()));
    assert_eq!(preset_by_name("Metric engineering"), Some(metric_preset()));
    assert_eq!(preset_by_name("US customary"), Some(us_preset()));
    assert_eq!(active_unit_preset(&si_preset()), "SI");
    assert_eq!(active_unit_preset(&us_preset()), "US customary");
    let mut custom = si_preset();
    custom.set(QuantityKind::Pressure, "bar");
    assert_eq!(active_unit_preset(&custom), "Custom");
}

#[test]
fn format_number_trims_trailing_zeros_and_gives_six_sig_figs() {
    assert_eq!(format_number(1.23), "1.23");
    assert_eq!(format_number(1.2345678), "1.23457");
    assert_eq!(format_number(0.0), "0");
    assert_eq!(format_number(1234567.0), "1234570");
    assert_eq!(format_number(0.00000123), "0.00000123");
}

#[test]
fn format_value_auto_scales_base_si_units() {
    use QuantityKind::*;
    assert_eq!(format_value(1500.0, Pressure, "Pa"), "1.5 kPa");
    assert_eq!(format_value(0.002, MassFlow, "kg/s"), "2.00 g/s");
    assert_eq!(format_value(293.15, Temperature, "K"), "293.1 K");
}

#[test]
fn format_value_does_not_auto_scale_non_base_units() {
    use QuantityKind::*;
    assert_eq!(format_value(101325.0, Pressure, "bar"), "1.01325 bar");
    assert!(format_value(101325.0, Pressure, "psi").contains("14.6959"));
    assert!(format_value(0.226796, MassFlow, "lbm/s").contains("0.5"));
    assert_eq!(format_value(373.15, Temperature, "C"), "100 °C");
}

#[test]
fn unknown_unit_id_falls_back_to_the_base_unit() {
    assert_eq!(unit_def(QuantityKind::Pressure, "furlong").id, "Pa");
}

#[test]
fn preferences_round_trip_through_json_with_camel_case_keys() {
    let json = serde_json::to_value(si_preset()).unwrap();
    assert_eq!(json["massFlow"], "kg/s");
    assert_eq!(json["heatTransferCoeff"], "W/(m²·K)");
    let back: UnitPreferences = serde_json::from_value(json).unwrap();
    assert_eq!(back, si_preset());
}

#[test]
fn stored_preferences_missing_a_kind_take_the_si_unit() {
    let stored: UnitPreferences = serde_json::from_str(r#"{"pressure":"bar"}"#).unwrap();
    let merged = UnitPreferences::merged_over_si(stored);
    assert_eq!(merged.get(QuantityKind::Pressure), "bar");
    assert_eq!(merged.get(QuantityKind::SpecificHeat), "J/(kg·K)");
}
