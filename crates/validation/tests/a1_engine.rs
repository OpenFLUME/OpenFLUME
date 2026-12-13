//! SP-125 A-1 engine balance case (port of `a1Engine.test.ts`;
//! `docs/validation/engine-balance-protocol.md`).  One baseline solve at
//! 7000 rpm and one nested balance on the shaft speed (about 6 s in all).
//! Gates are about 1.5 times the error measured when the case was first run.
//! Measured values at that run, model against the book
//!
//! ```text
//! baseline at 7000 rpm: balance residual +209 bhp (+0.77 % of the turbine
//! power), turbine power +0.17 %, injector end pressure +1.22 %, Pc +1.22 %,
//! c* +2.16 %, chamber oxidizer flow -0.97 %, gas generator pressure +0.17 %
//! balanced: shaft speed 7032.6 rpm (+0.47 %), residual below 1e-6 of the
//! turbine power, turbine power +0.87 %, injector end pressure +1.88 %
//! ```
//!
//! The solver cases are `#[ignore]`d until the steady solver is ported
//! (PORTING.md); data/sizing and the builder cross-check run now.

mod support;

use openflume_core::components::orifice::Orifice;
use openflume_core::validate::validate_network;
use openflume_validation::a1_engine::*;
use serde_json::Value;
use support::{assert_json_close, config_json, golden, solve_steady, to_json};

fn pct_err(model: f64, book: f64) -> f64 {
    (100.0 * (model / book - 1.0)).abs()
}

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.powi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

#[test]
fn the_printed_pressure_budgets_close() {
    assert_eq!(1505 - 25 - 35 - 150 - 200, 1095);
    assert_eq!(1720 - 10 - 15 - 110 - 290 - 200, 1095);
    assert_eq!(1505 - 25 - 25 - 615 - 10 - 120, 710);
    assert_eq!(1720 - 25 - 25 - 800 - 20 - 140, 710);
    // …and the same budgets in the data table.
    let sum = |d: &[(&str, f64)]| d.iter().map(|(_, x)| x).sum::<f64>();
    assert_eq!(1505.0 - sum(&A1.drops_lox), 1095.0);
    assert_eq!(1720.0 - sum(&A1.drops_fuel), 1095.0);
    assert_eq!(1505.0 - sum(&A1.drops_gg_lox), 710.0);
    assert_eq!(1720.0 - sum(&A1.drops_gg_fuel), 710.0);
}

#[test]
fn the_book_power_equations_reproduce_the_printed_turbine_power() {
    let hp = turbine_power_hp(92.0 * LB, 640.0 / 27.0, None);
    assert!(pct_err(hp, BOOK.turbine_hp) < 0.15);
}

#[test]
fn the_turbine_orifice_passes_92_lb_per_s_at_the_printed_inlet_state() {
    let o = Orifice::new(turbine_area(A1.turbine_r), 1.0);
    let m = o.mass_flow(
        640.0 * PSI,
        27.0 * PSI,
        A1.turbine_t,
        A1.turbine_r,
        A1.turbine_gamma,
    );
    close(m / LB, 92.0, 6);
}

#[test]
fn the_pump_curve_passes_through_its_design_point_and_scales_by_affinity() {
    let (q, rise) = (1.0, 1e7);
    let c1 = pump_curve(q, rise, 1.0, 1.2);
    let c2 = pump_curve(q, rise, 1.1, 1.2);
    let at = |c: &[[f64; 2]], x: f64| c.iter().find(|p| (p[0] - x).abs() < 1e-12).map(|p| p[1]);
    close(at(&c1, 1.0).unwrap(), rise, 6);
    close(at(&c2, 1.1).unwrap(), rise * 1.21, 4);
}

#[test]
fn the_built_network_is_valid_at_the_book_state() {
    let cfg = build_a1_network(A1.gg_injector_end_p, &A1Options::default(), None).unwrap();
    assert!(
        validate_network(&cfg).is_empty(),
        "{:?}",
        validate_network(&cfg)
    );
}

#[test]
#[ignore = "pending: solver port"]
fn the_baseline_station_pressures_flows_and_chamber_stay_near_the_book() {
    let base = a1_metrics(&solve_a1(&solve_steady, &A1Options::default()).unwrap()).unwrap();
    assert!(pct_err(base.injector_end, BOOK.injector_end) < 1.85);
    assert!(pct_err(base.pc, BOOK.pc) < 1.85);
    assert!(pct_err(base.cstar, BOOK.cstar) < 3.3);
    assert!(pct_err(base.mdot_ox, BOOK.mdot_ox) < 1.5);
    assert!(pct_err(base.mdot_fuel, BOOK.mdot_fuel) < 1.2);
    assert!(pct_err(base.lox["pump"], 1505.0) < 0.6);
    assert!(pct_err(base.fuel["pump"], 1720.0) < 0.4);
    assert!(pct_err(base.gg_injector_end, BOOK.gg_injector_end) < 0.3);
    assert!(pct_err(base.turbine_hp, BOOK.turbine_hp) < 0.3);
    // the balance residual at 7000 rpm is an output of about 0.8 percent
    assert!(base.residual_fraction.abs() < 0.0116);
    assert!(base.residual_fraction > 0.003);
    // the inner loop closes the gas generator flow onto the turbine flow
    assert!((base.gg_ox + base.gg_fuel - base.turbine_mdot).abs() < 1e-6);
}

#[test]
#[ignore = "pending: solver port"]
fn the_outer_iteration_closes_the_balance_at_a_shaft_speed_near_7000_rpm() {
    let bal = balance_a1(&solve_steady, FreeParameter::Speed, &A1Options::default()).unwrap();
    let m = &bal.metrics;
    assert!(m.residual_fraction.abs() < 1e-6);
    assert!(pct_err(m.rpm, BOOK.rpm) < 0.7);
    assert!(pct_err(m.turbine_hp, BOOK.turbine_hp) < 1.3);
    assert!(pct_err(m.injector_end, BOOK.injector_end) < 2.85);
    assert!(bal.iterations < 10);
}

// ---- cross-check against the TypeScript implementation --------------------------

#[test]
fn sizing_helpers_equal_the_typescript_values() {
    let g = golden("pure_cases.json");
    let a1g = &g["a1"];
    for c in a1g["turbineArea"].as_array().unwrap() {
        let r = c["R"].as_f64().unwrap();
        // Orifice flux: pow/sqrt of the critical-flow function.
        let have = turbine_area(r);
        let want = c["area"].as_f64().unwrap();
        assert!(
            (have - want).abs() <= 1e-13 * want,
            "turbineArea({r}): {have} vs {want}"
        );
    }
    assert_json_close(
        &to_json(&pump_curve(0.9, 1e7, 1.07, 1.2)),
        &a1g["pumpCurve"],
        0.0,
        "pumpCurve",
    );
    let have = [
        turbine_power_hp(92.0 * LB, 640.0 / 27.0, None),
        turbine_power_hp(80.0 * LB, 20.0, Some(1.2)),
    ];
    for (h, w) in have.iter().zip(a1g["turbinePower"].as_array().unwrap()) {
        let w = w.as_f64().unwrap();
        assert!((h - w).abs() <= 1e-13 * w.abs(), "{h} vs {w}");
    }
    // Printed data (pure arithmetic of the book values).
    let d = &a1g["data"];
    let chk = |k: &str, v: f64| assert_eq!(v, d[k].as_f64().unwrap(), "{k}");
    chk("rhoLox", A1.rho_lox);
    chk("rhoRp1", A1.rho_rp1);
    chk("loxDischargeP", A1.lox_discharge_p);
    chk("mdotOx", A1.mdot_ox);
    chk("throatArea", A1.throat_area);
    chk("turbineT", A1.turbine_t);
    chk("turbineCp", A1.turbine_cp);
    chk("turbineR", A1.turbine_r);
    chk("ggInjectorEndP", A1.gg_injector_end_p);
    chk("combustorDropP", A1.combustor_drop_p);
    let pairs: Vec<Value> = A1
        .drops_gg_fuel
        .iter()
        .map(|(n, x)| serde_json::json!([n, x]))
        .collect();
    assert_json_close(&Value::Array(pairs), &d["dropsGgFuel"], 0.0, "dropsGgFuel");
}

#[test]
fn builder_produces_the_typescript_network_configs() {
    let g = golden("builder_configs.json");
    for case in g["a1"].as_array().unwrap() {
        let o = &case["options"];
        let f = |k: &str| o.get(k).and_then(Value::as_f64);
        let options = A1Options {
            speed_ratio: f("speedRatio"),
            gg_orifice_scale: f("ggOrificeScale"),
            shutoff: f("shutoff"),
            turbine_r: f("turbineR"),
            scale_combustor_drop: o.get("scaleCombustorDrop").and_then(Value::as_bool),
        };
        let p_gg = case["pGg"].as_f64().unwrap();
        let cfg =
            build_a1_network(p_gg, &options, case.get("flow").and_then(Value::as_f64)).unwrap();
        assert_json_close(
            &config_json(&cfg),
            &case["config"],
            0.0,
            &format!("a1 pGg={p_gg} {o}"),
        );
    }
}
