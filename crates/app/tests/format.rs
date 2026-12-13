//! Port of `src/ui/tests/format.test.ts`.

use QuantityKind::*;
use openflume_app::state::format::*;
use openflume_app::state::units::*;

#[test]
fn format_sig_handles_zero_and_non_finite_values() {
    assert_eq!(format_sig(0.0, 4), "0");
    assert_eq!(format_sig(-0.0, 4), "0");
    assert_eq!(format_sig(f64::NAN, 4), "NaN");
    assert_eq!(format_sig(f64::INFINITY, 4), "Infinity");
    assert_eq!(format_sig(f64::NEG_INFINITY, 4), "-Infinity");
}

#[test]
fn format_sig_rounds_to_significant_figures_and_strips_trailing_zeros() {
    assert_eq!(format_sig(1.23456789, 4), "1.235");
    assert_eq!(format_sig(1.5, 4), "1.5");
    assert_eq!(format_sig(0.0291494, 4), "0.02915");
    assert_eq!(format_sig(2.000001, 4), "2");
    assert_eq!(format_sig(0.1, 4), "0.1");
}

#[test]
fn format_sig_respects_custom_sig_figs() {
    assert_eq!(format_sig(1.23456789, 2), "1.2");
    assert_eq!(format_sig(1.23456789, 6), "1.23457");
    assert_eq!(format_sig(123456.0, 3), "123,000");
}

#[test]
fn format_sig_adds_thousands_separators_at_one_thousand() {
    assert_eq!(format_sig(1234.0, 4), "1,234");
    assert_eq!(format_sig(1234000.0, 4), "1,234,000");
    assert_eq!(format_sig(-1234.0, 4), "-1,234");
    assert_eq!(format_sig(999999.0, 4), "1,000,000");
}

#[test]
fn format_sig_collapses_to_precision_exponent_edge_cases_inside_the_plain_window() {
    assert_eq!(format_sig(9999.9, 4), "10,000");
    assert_eq!(format_sig(-12345.0, 4), "-12,350");
}

#[test]
fn format_sig_uses_exponential_notation_only_outside_the_plain_window() {
    assert_eq!(format_sig(1e7, 4), "1e+7");
    assert_eq!(format_sig(123456789.0, 4), "1.235e+8");
    assert_eq!(format_sig(1e9, 4), "1e+9");
    assert_eq!(format_sig(-2.5e8, 4), "-2.5e+8");
    assert_eq!(format_sig(1e-12, 4), "1e-12");
    assert_eq!(format_sig(9.9999e-5, 4), "1e-4");
    assert_eq!(format_sig(0.0001, 4), "0.0001");
    assert_eq!(format_sig(9999999.0, 4), "10,000,000");
}

#[test]
fn format_sig_keeps_negatives_in_the_plain_window() {
    assert_eq!(format_sig(-0.0291494, 4), "-0.02915");
    assert_eq!(format_sig(-1e-12, 4), "-1e-12");
}

#[test]
fn format_sig_rounds_exact_ties_up_like_javascript() {
    // (2.5).toPrecision(1) === "3" and (0.125).toPrecision(2) === "0.13" in JS;
    // Rust's formatter would give "2" / "0.12" (ties to even).
    assert_eq!(format_sig(2.5, 1), "3");
    assert_eq!(format_sig(0.125, 2), "0.13");
    assert_eq!(openflume_app::state::js_fmt::to_fixed(2.5, 0), "3");
    assert_eq!(openflume_app::state::js_fmt::to_fixed(-2.5, 0), "-3");
    assert_eq!(openflume_app::state::js_fmt::to_fixed(-0.001, 2), "0.00");
}

#[test]
fn resolve_scale_auto_scales_base_si_pressure_to_one_unit_for_the_set() {
    let s = resolve_scale(&[101325.0, 200000.0], Pressure, None);
    assert_eq!(s.unit_id(), "kPa");
    assert_eq!(s.unit_label(), "kPa");
    assert!((s.convert(200000.0) - 200.0).abs() < 1e-9);
    assert!((s.convert(101325.0) - 101.325).abs() < 1e-9);
}

#[test]
fn resolve_scale_scales_up_to_mpa_and_down_to_pa() {
    assert_eq!(resolve_scale(&[5e6], Pressure, None).unit_id(), "MPa");
    assert_eq!(resolve_scale(&[0.002, 0.5], Pressure, None).unit_id(), "Pa");
}

#[test]
fn resolve_scale_scales_mass_flow() {
    assert_eq!(resolve_scale(&[0.0291494], MassFlow, None).unit_id(), "g/s");
    assert_eq!(resolve_scale(&[12.0], MassFlow, None).unit_id(), "kg/s");
}

#[test]
fn resolve_scale_scales_length_into_the_si_prefix_family() {
    let s = resolve_scale(&[0.02, 0.05], Length, None);
    assert_eq!(s.unit_id(), "cm");
    assert!((s.convert(0.02) - 2.0).abs() < 1e-9);
    assert_eq!(resolve_scale(&[0.002], Length, None).unit_id(), "mm");
    assert_eq!(resolve_scale(&[0.0002], Length, None).unit_id(), "µm");
    assert_eq!(
        resolve_scale(&[50e-6, 100e-6], Length, None).unit_id(),
        "µm"
    );
    assert_eq!(resolve_scale(&[3.0, 5.0], Length, None).unit_id(), "m");
}

#[test]
fn resolve_scale_never_picks_bar_atm_or_psi() {
    assert_eq!(resolve_scale(&[2e5], Pressure, None).unit_id(), "kPa");
    assert_eq!(resolve_scale(&[3e6], Pressure, None).unit_id(), "MPa");
}

#[test]
fn resolve_scale_never_auto_scales_offset_units_or_kinds_without_a_family() {
    assert_eq!(
        resolve_scale(&[300.0, 400.0], Temperature, None).unit_id(),
        "K"
    );
    assert_eq!(
        resolve_scale(&[300.0], Temperature, Some("C")).unit_id(),
        "C"
    );
    assert_eq!(resolve_scale(&[0.5, 3600.0], Time, None).unit_id(), "s");
    assert_eq!(
        resolve_scale(&[std::f64::consts::PI], Angle, None).unit_id(),
        "deg"
    );
    assert_eq!(resolve_scale(&[1000.0], Dimensionless, None).unit_id(), "-");
}

#[test]
fn resolve_scale_handles_degenerate_inputs() {
    assert_eq!(resolve_scale(&[], Pressure, None).unit_id(), "Pa");
    assert_eq!(
        resolve_scale(&[0.0, 0.0, -0.0], Pressure, None).unit_id(),
        "Pa"
    );
    let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    assert_eq!(resolve_scale(&bad, Pressure, None).unit_id(), "Pa");
    assert_eq!(resolve_scale(&[1e-12], Pressure, None).unit_id(), "Pa");
    assert_eq!(resolve_scale(&[1e12], Pressure, None).unit_id(), "MPa");
}

#[test]
fn resolve_scale_honours_a_non_base_user_preference_verbatim() {
    let s = resolve_scale(&[101325.0, 200000.0], Pressure, Some("psi"));
    assert_eq!(s.unit_id(), "psi");
    assert!((s.convert(101325.0) - 14.6959).abs() < 5e-4);
    let bar = resolve_scale(&[101325.0], Pressure, Some("bar"));
    assert!((bar.convert(101325.0) - 1.01325).abs() < 5e-6);
}

#[test]
fn format_with_unit_auto_scales_base_si_preferences() {
    let si = si_preset();
    assert_eq!(format_with_unit(1500.0, Pressure, Some(&si), 4), "1.5 kPa");
    assert_eq!(
        format_with_unit(0.0291494, MassFlow, Some(&si), 4),
        "29.15 g/s"
    );
    assert_eq!(format_with_unit(0.0, Pressure, Some(&si), 4), "0 Pa");
}

#[test]
fn format_with_unit_respects_explicit_unit_preferences() {
    assert_eq!(
        format_with_unit(101325.0, Pressure, Some(&us_preset()), 4),
        "14.7 psi"
    );
    assert_eq!(
        format_with_unit(373.15, Temperature, Some(&metric_preset()), 4),
        "100 °C"
    );
    assert_eq!(
        format_with_unit(0.45359237, MassFlow, Some(&us_preset()), 4),
        "1 lbm/s"
    );
}

#[test]
fn format_with_unit_omits_the_dimensionless_placeholder() {
    assert_eq!(
        format_with_unit(0.6, Dimensionless, Some(&si_preset()), 4),
        "0.6"
    );
}

#[test]
fn format_in_scale_reuses_a_resolved_scale() {
    let scale = resolve_scale(&[101325.0, 200000.0], Pressure, None);
    assert_eq!(format_in_scale(101325.0, &scale, 4), "101.3 kPa");
    assert_eq!(format_in_scale(200000.0, &scale, 4), "200 kPa");
}

#[test]
fn clamp_display_delta_clamps_fp_noise() {
    assert_eq!(
        clamp_display_delta(300.00000000000006 - 300.0, 300.0, 4),
        0.0
    );
    assert_eq!(clamp_display_delta(-5.684341886080801e-14, 300.0, 4), 0.0);
    assert_eq!(clamp_display_delta(2.0, 1e16, 4), 0.0);
    assert_eq!(clamp_display_delta(-1e-15, 0.5, 4), 0.0);
    assert_eq!(clamp_display_delta(1e-13, 0.0, 4), 0.0);
}

#[test]
fn clamp_display_delta_clamps_below_half_of_the_last_displayed_digit() {
    assert_eq!(clamp_display_delta(0.01, 300.0, 4), 0.0);
    assert_eq!(clamp_display_delta(-0.04, 300.0, 4), 0.0);
    assert_eq!(clamp_display_delta(0.5, 300.0, 4), 0.5);
    assert_eq!(clamp_display_delta(0.01, 300.0, 6), 0.01);
    assert_eq!(clamp_display_delta(0.0001, 300.0, 6), 0.0);
}

#[test]
fn clamp_display_delta_keeps_real_deltas_and_returns_positive_zero() {
    assert_eq!(clamp_display_delta(-1.5, 100.0, 4), -1.5);
    assert_eq!(clamp_display_delta(250.0, 101325.0, 4), 250.0);
    assert_eq!(clamp_display_delta(0.25, 0.0, 4), 0.25);
    assert!(clamp_display_delta(-1e-20, 1.0, 4).is_sign_positive());
    assert!(clamp_display_delta(f64::NAN, 100.0, 4).is_nan());
    assert_eq!(clamp_display_delta(f64::INFINITY, 100.0, 4), f64::INFINITY);
    assert_eq!(
        clamp_display_delta(f64::NEG_INFINITY, 100.0, 4),
        f64::NEG_INFINITY
    );
}
