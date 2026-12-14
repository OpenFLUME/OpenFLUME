//! Port of `src/ui/tests/advancedComponents.test.ts`: the advanced user-component
//! examples shipped in `library/components/` (Rhai now; the TS test read the
//! `*.component.js` sources):
//!
//!   - dome-regulator: proportional-opening pressure law (tanh opening vs `pTo`,
//!     fully-open fallback when `pTo` is unavailable);
//!   - re-k-factor: Reynolds-table K interpolation (K decreasing with Re, finite
//!     behaviour at zero / near-zero flow);
//!   - heated-resistance: K-factor pressure drop plus the ε-NTU `heat` callback
//!     (sign of Q, graceful ṁ → 0 limit);
//!   - the extension example network validates (the TS "embedded code matches the
//!     library file" drift check is `crates/app/tests/component_library.rs`).
//!
//! The closed-form physics of the three components is in `library_components.rs`.

use indexmap::IndexMap;
use openflume_core::components::{BranchComponent, DropContext, UserDefinedComponent};
use openflume_core::text::parse_text;
use openflume_core::usercode::sandbox::{UserComponentDefinition, compile_user_component};
use openflume_core::validate::validate_network;

fn load(name: &str) -> UserComponentDefinition {
    let path = format!(
        "{}/../../library/components/{name}.component.rhai",
        env!("CARGO_MANIFEST_DIR")
    );
    let src = std::fs::read_to_string(&path).unwrap();
    compile_user_component(&src, &format!("library/{name}")).unwrap()
}

fn params(kv: &[(&str, f64)]) -> IndexMap<String, f64> {
    kv.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

/// Default parameter values mirror the metadata defaults in each source.
fn dome_params() -> IndexMap<String, f64> {
    params(&[
        ("P_dome", 200000.0),
        ("CdA_max", 1e-4),
        ("band", 50000.0),
        ("eps", 1000.0),
    ])
}

fn dome_dp(p_to: Option<f64>) -> f64 {
    let c = UserDefinedComponent::new(load("dome-regulator"), Some(&dome_params()), None, None);
    let ctx = DropContext {
        t: Some(0.0),
        p_to,
        ..DropContext::default()
    };
    c.pressure_drop(0.1, 1000.0, 1e-3, &ctx).unwrap()
}

fn rek_dp(mdot: f64) -> f64 {
    let p = params(&[("diameter", 0.02), ("area", 3.14e-4)]);
    let c = UserDefinedComponent::new(load("re-k-factor"), Some(&p), Some(3.14e-4), None);
    c.pressure_drop(
        mdot,
        1000.0,
        1e-3,
        &DropContext {
            t: Some(0.0),
            ..DropContext::default()
        },
    )
    .unwrap()
}

fn heated(wall_temp: f64) -> UserDefinedComponent {
    let p = params(&[
        ("K", 2.0),
        ("area", 1e-4),
        ("ua", 10.0),
        ("wallTemp", wall_temp),
    ]);
    UserDefinedComponent::new(load("heated-resistance"), Some(&p), Some(1e-4), None)
}

fn heat(mdot: f64, wall_temp: f64) -> f64 {
    heated(wall_temp)
        .branch_heat(mdot, 280.0, 4180.0, None, None, None)
        .unwrap()
}

mod dome_regulator_component {
    use super::*;

    #[test]
    fn compiles_successfully() {
        assert_eq!(load("dome-regulator").metadata.name, "dome-regulator");
    }

    #[test]
    fn returns_a_finite_dp_for_typical_args() {
        let dp = dome_dp(Some(150000.0));
        assert!(dp.is_finite());
        assert!(dp > 0.0);
    }

    #[test]
    fn drops_more_pressure_as_p_to_approaches_p_dome_valve_closing() {
        // Higher downstream pressure → smaller opening → larger ΔP at fixed ṁ.
        assert!(dome_dp(Some(190000.0)) > dome_dp(Some(100000.0)));
    }

    #[test]
    fn is_nearly_closed_very_large_dp_when_p_to_above_p_dome_plus_band() {
        let dp = dome_dp(Some(260000.0));
        assert!(dp.is_finite());
        // Opening ~8 % → CdA floored tiny → ΔP orders of magnitude above the open valve.
        assert!(dp > 1e8, "{dp}");
    }

    #[test]
    fn is_fully_open_small_dp_when_p_to_far_below_p_dome() {
        let (open, closed) = (dome_dp(Some(50000.0)), dome_dp(Some(260000.0)));
        assert!(open.is_finite());
        assert!(open > 0.0);
        assert!(open < closed / 100.0);
    }

    #[test]
    fn falls_back_to_fully_open_when_p_to_is_undefined() {
        let (fallback, open) = (dome_dp(None), dome_dp(Some(50000.0)));
        assert!(fallback.is_finite());
        // Same magnitude as the wide-open sensed case (tanh opening at 50 kPa ≈ 0.9975).
        assert!((fallback - open).abs() / open < 0.02);
    }
}

mod re_k_factor_component {
    use super::*;

    #[test]
    fn compiles_successfully() {
        assert_eq!(load("re-k-factor").metadata.name, "re-k-factor");
    }

    #[test]
    fn returns_a_finite_dp_for_typical_args() {
        let dp = rek_dp(0.01);
        assert!(dp.is_finite());
        assert!(dp > 0.0);
    }

    #[test]
    fn has_a_higher_effective_k_at_low_re_than_at_high_re() {
        // ΔP = K·ṁ²/(2ρA²) → K ∝ ΔP/ṁ² at fixed ρ/area.
        let (m_low, m_high) = (1e-5, 0.1);
        let k_low = rek_dp(m_low) / (m_low * m_low);
        let k_high = rek_dp(m_high) / (m_high * m_high);
        // Laminar-table K ≈ 50 vs turbulent K ≈ 2.4: a large, unambiguous margin.
        assert!(k_low > k_high * 5.0, "{k_low} vs {k_high}");
    }

    #[test]
    fn returns_exactly_0_at_zero_flow_no_nan() {
        assert_eq!(rek_dp(0.0), 0.0);
    }

    #[test]
    fn stays_finite_at_very_low_flow_mdot_1e_12() {
        let dp = rek_dp(1e-12);
        assert!(!dp.is_nan());
        assert!(dp.is_finite());
        assert!(dp >= 0.0);
    }
}

mod heated_resistance_component {
    use super::*;

    #[test]
    fn compiles_successfully() {
        assert_eq!(load("heated-resistance").metadata.name, "heated-resistance");
    }

    #[test]
    fn returns_a_finite_dp_for_typical_args() {
        let ctx = DropContext {
            t: Some(0.0),
            ..DropContext::default()
        };
        let dp = heated(350.0)
            .pressure_drop(0.01, 1000.0, 1e-3, &ctx)
            .unwrap();
        assert!(dp.is_finite());
        assert!(dp > 0.0);
    }

    #[test]
    fn provides_a_heat_callback_returning_finite_w_for_typical_args() {
        assert!(load("heated-resistance").has_heat());
        assert!(heat(0.01, 350.0).is_finite());
    }

    #[test]
    fn sends_heat_to_about_0_as_mdot_goes_to_0() {
        assert!(heat(0.0, 350.0).abs() < 1e-6);
    }

    #[test]
    fn heats_q_above_0_when_wall_temp_above_t_up() {
        assert!(heat(0.01, 350.0) > 0.0);
    }

    #[test]
    fn cools_q_below_0_when_wall_temp_below_t_up() {
        assert!(heat(0.01, 250.0) < 0.0);
    }
}

mod advanced_component_example_networks {
    use super::*;

    #[test]
    fn extension_advanced_example_validates_with_no_errors() {
        let path = format!(
            "{}/../../examples/extension-cryo-tank-vent-control-transient.fn",
            env!("CARGO_MANIFEST_DIR")
        );
        let parsed = parse_text(&std::fs::read_to_string(path).unwrap());
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let cfg = parsed.config.unwrap();
        assert_eq!(serde_json::to_value(cfg.meta.version).unwrap(), 2);
        assert_eq!(validate_network(&cfg), Vec::<String>::new());
    }

    #[test]
    fn library_file_compiles_and_metadata_round_trips() {
        for key in ["heated-resistance", "re-k-factor"] {
            assert_eq!(load(key).metadata.name, key);
        }
    }
}
