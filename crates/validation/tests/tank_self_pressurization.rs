//! Hasan, Lin & Van Dresar (NASA TM-103804, 1991) self-pressurization of a 4.89
//! m³ liquid-hydrogen tank against OpenFLUME's lumped real-fluid tank
//! (scientific tier).  Defined once in `tank_self_pressurization` and rendered
//! by the tank-pressurization report.
//!
//! The transient solves run the transient solver; the geometry, the
//! transcribed cases, the analytic (ρ, u)-flash reference and the network are
//! checked too (and against the TypeScript values).

mod support;

use openflume_core::schema::{BranchComponent, Param};
use openflume_core::validate::validate_network;
use openflume_validation::tank_self_pressurization::*;
use serde_json::{Value, json};
use support::{assert_json_close, config_json, golden, solve_transient, to_json};

fn cases() -> Vec<HasanCase> {
    hasan_cases().unwrap()
}

fn solved() -> Vec<HasanResult> {
    cases()
        .iter()
        .map(|c| solve_hasan(&solve_transient, c).unwrap())
        .collect()
}

#[test]
fn transcribes_the_three_heat_flux_cases() {
    let c = cases();
    assert_eq!(c.len(), 3);
    assert_eq!(
        c.iter().map(|c| c.heat_flux).collect::<Vec<_>>(),
        [0.35, 2.0, 3.5]
    );
    for case in &c {
        assert!(case.p_low < case.p_high);
    }
}

#[test]
fn every_solve_converges_and_the_closed_valve_carries_no_meaningful_flow() {
    let results = solved();
    assert_eq!(results.len(), 3);
    for r in &results {
        assert!(r.converged);
        assert!(r.valve_leak < 1e-5);
    }
}

#[test]
fn the_lumped_tank_reproduces_the_homogeneous_rise_rate_analytic_within_0_5_percent() {
    for r in solved() {
        assert!((r.model - r.analytic).abs() / r.analytic < 0.005);
    }
}

#[test]
fn agrees_with_the_papers_homogeneous_model_within_7_percent() {
    for r in solved() {
        assert!((r.model - r.case.paper_homogeneous).abs() / r.case.paper_homogeneous < 0.07);
    }
}

#[test]
fn under_predicts_the_measured_stratified_rise_increasingly_with_heat_flux() {
    let results = solved();
    let ratios: Vec<f64> = results
        .iter()
        .map(|r| r.case.measured_steady_boiloff / r.model)
        .collect();
    assert!(ratios[0] > 1.0);
    assert!(ratios[0] < 1.15);
    assert!(ratios[1] > 2.2);
    assert!(ratios[2] > 2.8);
    assert!(ratios[2] < 3.3);
}

#[test]
fn the_analytic_reference_is_within_the_bands_the_model_is_held_to() {
    // The model equals the analytic homogeneous rate to 0.5 % and the paper's
    // homogeneous rate to 7 % (above), so the analytic reference stays within
    // 7.5 % of the paper's and the measured-to-analytic ratios keep the shape
    // the model's do.  (A consequence of the TypeScript bands, evaluated
    // without a network solve.)
    let c = cases();
    for case in &c {
        let analytic = analytic_homogeneous_rate(case).unwrap();
        assert!(
            (analytic - case.paper_homogeneous).abs() / case.paper_homogeneous < 0.075,
            "{} W/m²: {analytic} vs {}",
            case.heat_flux,
            case.paper_homogeneous
        );
    }
}

#[test]
fn the_hasan_network_is_valid() {
    for case in cases() {
        let cfg = hasan_config(&case).unwrap();
        assert!(validate_network(&cfg).is_empty());
    }
}

// ---- cross-check against the TypeScript implementation -------------------------------------

#[test]
fn geometry_cases_and_analytic_rates_equal_the_typescript_values() {
    let g = golden("pure_cases.json");
    let h = &g["hasan"];
    let t = HASAN_TANK;
    assert_json_close(
        &json!({"volume": t.volume, "majorDiameter": t.major_diameter, "axisRatio": t.axis_ratio,
                "liquidVolumeFraction": t.liquid_volume_fraction}),
        &h["tank"],
        0.0,
        "tank",
    );
    let a = hasan_wall_area();
    assert_json_close(
        &json!({"area": a.area, "scale": a.scale}),
        &h["area"],
        1e-13,
        "area",
    );
    let have: Vec<Value> = cases()
        .iter()
        .map(|c| {
            let mut o = json!({
                "heatFlux": c.heat_flux, "pLow": c.p_low, "pHigh": c.p_high,
                "measuredSteadyBoiloff": c.measured_steady_boiloff, "paperHomogeneous": c.paper_homogeneous,
            });
            o["measuredIsothermal"] = c.measured_isothermal.map_or(Value::Null, |v| json!(v));
            o
        })
        .collect();
    assert_json_close(&Value::Array(have), &h["cases"], 0.0, "cases");
    for (c, want) in cases().iter().zip(h["analytic"].as_array().unwrap()) {
        let have = analytic_homogeneous_rate(c).unwrap();
        let w = want.as_f64().unwrap();
        // 80 bisections over EOS (ρ, u) flashes.
        assert!(
            (have - w).abs() <= 1e-9 * w,
            "{} W/m²: {have} vs {w}",
            c.heat_flux
        );
    }
}

#[test]
fn the_network_equals_the_one_the_typescript_solve_received() {
    let g = golden("builder_configs.json");
    for (c, case) in cases().iter().zip(g["tank"].as_array().unwrap()) {
        let cfg = hasan_config(c).unwrap();
        // dt, endTime, the initial quality and the heat input derive from EOS
        // flashes: ~1e-12 relative.
        assert_json_close(
            &config_json(&cfg),
            &case["transient"][0],
            1e-9,
            &format!("{} W/m²", c.heat_flux),
        );
        assert_json_close(
            &to_json(&c.heat_flux),
            &case["case"]["heatFlux"],
            0.0,
            "heat flux",
        );
    }
}

/// Exemption (issue #88): 0.4.1 closed the boundary valve to an effective
/// area of 1e-9 m², so the TypeScript result includes that leak, 1.6e-6
/// kg/s.  The solve is compared with the leak given back as `leakage` =
/// 1e-9 m² / (C_d A), the same effective area to one ulp.  Without it the
/// model rate moves by up to 0.15 % (0.35 W/m²: 0.058097 → 0.058183 Pa/s),
/// onto the analytic rate.
#[test]
fn the_solve_equals_the_typescript_result() {
    let g = golden("builder_configs.json");
    let with_the_0_4_1_leak = |c: &HasanCase| {
        let mut cfg = hasan_config(c).unwrap();
        for b in &mut cfg.branches {
            if let BranchComponent::Valve {
                area, cd, leakage, ..
            } = &mut b.component
            {
                let cd_a = cd.value().unwrap() * area.value().unwrap();
                *leakage = Some(Param::from(1e-9 / cd_a));
            }
        }
        let res = solve_transient(&cfg).unwrap();
        hasan_result_from_result(c, analytic_homogeneous_rate(c).unwrap(), &res).unwrap()
    };
    let solved: Vec<HasanResult> = cases().iter().map(with_the_0_4_1_leak).collect();
    for (r, case) in solved.iter().zip(g["tank"].as_array().unwrap()) {
        let want = &case["result"];
        assert_eq!(r.converged, want["converged"].as_bool().unwrap());
        assert_eq!(r.steps, want["steps"].as_u64().unwrap() as usize);
        // Exemption (issue #63): the tank is two-phase, so the leak through
        // the closed valve follows the homogeneous-equilibrium law, which
        // passes about 1 % less than 0.4.1's Bernoulli law on the mixture
        // density at the same drop.  The model rate moves by +1.04e-4,
        // +3.9e-5 and +2.3e-5 relative (0.058097 → 0.058103 Pa/s at the
        // lowest flux), toward the analytic rate, and is compared to 1.2e-4.
        // The analytic rate does not involve the valve and keeps 1e-6.
        for (have, key, tol) in [(r.model, "model", 1.2e-4), (r.analytic, "analytic", 1e-6)] {
            let w = want[key].as_f64().unwrap();
            assert!((have - w).abs() <= tol * w, "{key}: {have} vs {w}");
        }
    }
}
