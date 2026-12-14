//! Published microfluidic network cases (scientific tier — excluded from the
//! fast PR gate in `vitest.fast.config.ts`; port of `microfluidics.test.ts`).
//!
//! Each case is defined once in `microfluidics` and rendered by the
//! microfluidics report.  Tolerances below reflect what each paper actually
//! provides: a measurement with its error bar, the authors' own model value,
//! or an exact reference computed here.
//!
//! The network solves are `#[ignore]`d until the solver is ported (steady for
//! Vasilakis/Tan/Guermonprez/Reis, transient for Lee).  Everything that is an
//! independent reference — the ladder nodal solve, Hagen–Poiseuille, the
//! Young–Laplace pressures — runs now, and the case networks are cross-checked
//! against what the TypeScript builders produced (`golden/builder_configs.json`).

mod support;

use openflume_validation::microfluidics::*;
use serde_json::{Value, json};
use support::{assert_json_close, config_json, golden, solve_steady, solve_transient};

// ---- Vasilakis et al. 2019 — pressure/flow-balanced serial-dilution cell -----------------

#[test]
#[ignore = "pending: solver port"]
fn vasilakis_balances_both_inlet_pressures_at_the_comsol_value() {
    let r = vasilakis_2019(&solve_steady).unwrap();
    let pub_ = vasilakis_2019_data().published;
    for p in [r.inlet_pressure_a, r.inlet_pressure_b] {
        assert!((p - pub_.inlet_pressure_comsol).abs() / pub_.inlet_pressure_comsol < 0.01);
    }
    // The design goal: equal pressure at both inlets.
    assert!((r.inlet_pressure_a - r.inlet_pressure_b).abs() < 0.2);
}

#[test]
#[ignore = "pending: solver port"]
fn vasilakis_produces_the_2_to_3_design_dilution_ratio_within_the_measurement_accuracy() {
    let r = vasilakis_2019(&solve_steady).unwrap();
    let pub_ = vasilakis_2019_data().published;
    assert!((r.ratio - pub_.ratio_design).abs() < 0.005);
    // The paper judges its measurements against the glucose meter's ±10 %
    // accuracy (§3.2): both measured stage-1 ratios lie inside that band of
    // the model.  By its own SD the 0.4 µL/min point (0.70 ± 0.01) is ~3σ
    // above the design value — reported, not hidden, in the report.
    for m in pub_.ratio_measured {
        assert!((r.ratio - m.mean).abs() <= 0.1 * m.mean);
    }
    let low = pub_.ratio_measured[0];
    assert!((r.ratio - low.mean).abs() <= 2.0 * low.sd);
}

// ---- Tan & Takeuchi 2007 — hydrodynamic trap design rule ---------------------------------

#[test]
#[ignore = "pending: solver port"]
fn tan_takeuchi_reproduces_q1_over_q2_of_both_devices_and_predicts_which_one_traps_beads() {
    for d in tan_takeuchi_2007(&solve_steady).unwrap() {
        assert!(
            (d.ratio - d.device.ratio_paper).abs() < 0.01,
            "device {}",
            d.device.id
        );
        assert_eq!(d.predicts_trapping, d.device.trapped);
    }
}

// ---- Guermonprez, Michelin & Baroud 2015 — 20-branch ladder manifold ----------------------

#[test]
#[ignore = "pending: solver port"]
fn guermonprez_matches_the_papers_distribution_statement_and_an_exact_nodal_solve() {
    for c in GUERMONPREZ_2015_CASES {
        let r = guermonprez_ladder(&solve_steady, GUERMONPREZ_2015_BRANCHES, c.ratio).unwrap();
        for (f, reference) in r.fractions.iter().zip(&r.reference) {
            assert!((f - reference).abs() < 1e-9, "R/Rb = {}", c.ratio);
        }
        if let Some(e) = c.end_share {
            assert!((r.end_share - e).abs() < 0.02);
        }
        if let Some(s) = c.max_spread {
            assert!(r.spread <= s);
        }
    }
}

fn reference_stats(n: usize, ratio: f64) -> (f64, f64) {
    let f = guermonprez_reference(n, ratio).unwrap();
    let end_share = f[0] + f[1] + f[n - 2] + f[n - 1];
    let max = f.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min = f.iter().copied().fold(f64::INFINITY, f64::min);
    (end_share, max - min)
}

#[test]
fn guermonprez_independent_nodal_reference_matches_the_papers_distribution_statement() {
    // The same statements the solver result is held to above (the solver
    // result equals this reference to 1e-9): the reference is the exact
    // solution of the network and needs no solver.
    for c in GUERMONPREZ_2015_CASES {
        let (end_share, spread) = reference_stats(GUERMONPREZ_2015_BRANCHES, c.ratio);
        if let Some(e) = c.end_share {
            assert!(
                (end_share - e).abs() < 0.02,
                "R/Rb = {}: {end_share}",
                c.ratio
            );
        }
        if let Some(s) = c.max_spread {
            assert!(spread <= s, "R/Rb = {}: {spread}", c.ratio);
        }
    }
}

#[test]
fn guermonprez_reference_fractions_sum_to_one_and_are_symmetric() {
    let f = guermonprez_reference(20, 0.43).unwrap();
    assert!((f.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    // The Z layout (inlet top-left, outlet bottom-right) makes the flow
    // distribution symmetric about the ladder centre.
    for i in 0..10 {
        assert!((f[i] - f[19 - i]).abs() < 1e-9, "branch {i}");
    }
}

// ---- Reis et al. 2021 — gravity-driven microcapillary siphon ------------------------------

#[test]
#[ignore = "pending: solver port"]
fn reis_equals_hagen_poiseuille_for_10_bores_under_hydrostatic_head() {
    let r = reis_2021_flow(&solve_steady, REIS_2021.measured.h_over_l, None).unwrap();
    assert!((r.solved - r.hagen_poiseuille).abs() / r.hagen_poiseuille < 1e-9);
}

#[test]
#[ignore = "pending: solver port"]
fn reis_brackets_the_measured_flow_within_the_stated_bore_diameter_uncertainty() {
    let c = REIS_2021;
    let lo = reis_2021_flow(
        &solve_steady,
        c.measured.h_over_l,
        Some(c.diameter - c.diameter_sd),
    )
    .unwrap()
    .solved;
    let hi = reis_2021_flow(
        &solve_steady,
        c.measured.h_over_l,
        Some(c.diameter + c.diameter_sd),
    )
    .unwrap()
    .solved;
    assert!(lo < c.measured.flow);
    assert!(hi > c.measured.flow);
}

#[test]
#[ignore = "pending: solver port"]
fn reis_gives_about_2_5_ul_per_s_for_the_fig2_devices() {
    let c = REIS_2021;
    let r = reis_2021_flow(&solve_steady, c.fig2.h / c.fig2.l, None).unwrap();
    assert!((r.solved - c.fig2.flow).abs() / c.fig2.flow < 0.1);
}

#[test]
fn reis_hagen_poiseuille_reference_brackets_the_measured_flow() {
    // The solved flow equals this reference to 1e-9 (first Reis case), so the
    // bracketing claims hold for the reference itself.
    let c = REIS_2021;
    let lo = reis_2021_hagen_poiseuille(c.measured.h_over_l, c.diameter - c.diameter_sd);
    let hi = reis_2021_hagen_poiseuille(c.measured.h_over_l, c.diameter + c.diameter_sd);
    assert!(lo < c.measured.flow);
    assert!(hi > c.measured.flow);
    let fig2 = reis_2021_hagen_poiseuille(c.fig2.h / c.fig2.l, c.diameter);
    assert!((fig2 - c.fig2.flow).abs() / c.fig2.flow < 0.1);
}

// ---- Olanrewaju et al. 2016 — capillaric-circuit valve and pump pressures ------------------

#[test]
fn olanrewaju_reproduces_table_1_rbv_pressures_with_per_wall_young_laplace() {
    let r = olanrewaju_2016();
    for v in &r.rbv {
        assert!(
            (v.solved - v.entry.p).abs() / v.entry.p.abs() < 0.015,
            "{} x {} µm",
            v.entry.w,
            v.entry.h
        );
    }
}

#[test]
fn olanrewaju_records_that_the_stated_95_degree_cover_angle_does_not_reproduce_table_1() {
    // A finding about the source, pinned so the report stays honest: 95°
    // under-predicts every tabulated valve by 3–6 %, 89° matches.
    for v in &olanrewaju_2016().rbv {
        let e = (v.solved_rbv_text_angle - v.entry.p).abs() / v.entry.p.abs();
        assert!(e > 0.03, "{e}");
        assert!(e < 0.06, "{e}");
    }
}

#[test]
fn olanrewaju_gives_the_minus_736_pa_capillary_pump_within_2_percent_from_the_advancing_angles() {
    let r = olanrewaju_2016();
    assert!((r.pump.solved - r.pump.entry.p).abs() / r.pump.entry.p.abs() < 0.02);
    assert_eq!(OLANREWAJU_2016.advancing_cover, 114.0);
}

// ---- Lee, Rahman, Laoui & Karnik 2012 — bubble-damped syringe network ----------------------

fn max_rel(r: &Lee2012Result) -> f64 {
    let mut err: f64 = 0.0;
    let mut scale: f64 = 0.0;
    for (i, q) in r.q1.iter().enumerate() {
        err = err.max((q - r.reference[i]).abs());
        scale = scale.max(r.reference[i].abs());
    }
    err / scale
}

#[test]
#[ignore = "pending: transient port"]
fn lee_follows_the_exact_isothermal_bubble_ode_for_2_5_and_10_ul_bubbles() {
    for v in LEE_2012.bubbles {
        assert!(
            max_rel(&lee_2012(&solve_transient, v, 1e-9, 200.0).unwrap()) < 2e-3,
            "{v} µL"
        );
    }
}

#[test]
#[ignore = "pending: transient port"]
fn lee_does_so_at_the_ui_default_tolerance_too() {
    // flow-scaled Newton stopping test
    assert!(max_rel(&lee_2012(&solve_transient, 5.0, 1e-6, 200.0).unwrap()) < 2e-3);
}

#[test]
#[ignore = "pending: transient port"]
fn lee_collapses_the_responses_onto_one_curve_in_t_over_t0() {
    // t0 = V0·R3/P0, as the paper reports.
    let small = lee_2012(&solve_transient, 2.0, 1e-9, 200.0).unwrap();
    let large = lee_2012(&solve_transient, 10.0, 1e-9, 200.0).unwrap();
    assert_eq!(small.q1.len(), large.q1.len());
    for (i, q) in small.q1.iter().enumerate() {
        assert!((q - large.q1[i]).abs() / small.q1[0] < 1e-9);
    }
}

#[test]
fn lee_setup_collapses_onto_t_over_t0() {
    // The time grid of the case scales with t0 = V0·R3/P0 (same number of
    // steps for every bubble size), which is what makes the curves collapse.
    let a = lee_2012_setup(2.0, 200.0);
    let b = lee_2012_setup(10.0, 200.0);
    assert!((b.t0 / a.t0 - 5.0).abs() < 1e-12);
    assert!((a.t_end / a.t0 - b.t_end / b.t0).abs() < 1e-9);
    assert!((a.t_step / a.t0 - 40.0 / 200.0).abs() < 1e-12);
}

// ---- cross-check against the TypeScript implementation ------------------------------------------

#[test]
fn pure_cases_equal_the_typescript_values() {
    let g = golden("pure_cases.json");
    let r = olanrewaju_2016();
    let rbv: Vec<Value> = r
        .rbv
        .iter()
        .map(|v| json!({"w": v.entry.w, "h": v.entry.h, "p": v.entry.p, "solved": v.solved, "solvedRbvTextAngle": v.solved_rbv_text_angle}))
        .collect();
    let have = json!({
        "rbv": rbv,
        "pump": {"w": r.pump.entry.w, "h": r.pump.entry.h, "p": r.pump.entry.p, "solved": r.pump.solved},
    });
    // cos of degrees: libm vs V8.
    assert_json_close(&have, &g["olanrewaju"], 1e-13, "olanrewaju");

    let v = vasilakis_2019_data();
    let channels: Vec<Value> = v
        .channels
        .iter()
        .map(|c| json!({"id": c.id, "from": c.from, "to": c.to, "w": c.w, "L": c.l}))
        .collect();
    assert_json_close(
        &Value::Array(channels),
        &g["vasilakisData"]["channels"],
        0.0,
        "vasilakis channels",
    );
    assert_eq!(v.height, g["vasilakisData"]["height"].as_f64().unwrap());
    assert_eq!(
        v.inlet_flow,
        g["vasilakisData"]["inletFlow"].as_f64().unwrap()
    );
    assert_eq!(LEE_2012.q2_after, g["leeData"]["q2After"].as_f64().unwrap());
    assert_eq!(
        LEE_2012.syringe_volume,
        g["leeData"]["syringeVolume"].as_f64().unwrap()
    );
}

fn ladder_case_config(n: usize, ratio: f64) -> Value {
    config_json(&guermonprez_ladder_config(n, ratio).unwrap())
}

#[test]
fn case_networks_equal_the_typescript_builders() {
    let g = golden("builder_configs.json");
    let m = &g["micro"];

    assert_json_close(
        &config_json(&vasilakis_2019_config().unwrap()),
        &m["vasilakis"]["steady"][0],
        0.0,
        "vasilakis",
    );
    assert_json_close(
        &config_json(&vasilakis_2019_config().unwrap()),
        &m["vasilakis"]["config"],
        0.0,
        "vasilakis (returned)",
    );

    for (i, d) in TAN_TAKEUCHI_2007_DEVICES.iter().enumerate() {
        assert_json_close(
            &config_json(&tan_takeuchi_2007_config(d).unwrap()),
            &m["tanTakeuchi"]["steady"][i],
            0.0,
            &format!("tan-takeuchi {}", d.id),
        );
    }

    for case in m["ladder"].as_array().unwrap() {
        let (n, ratio) = (
            case["n"].as_u64().unwrap() as usize,
            case["ratio"].as_f64().unwrap(),
        );
        assert_json_close(
            &ladder_case_config(n, ratio),
            &case["steady"][0],
            0.0,
            &format!("ladder {n} {ratio}"),
        );
        // The independent nodal reference (computed by the generator from the
        // same topology).
        let reference = guermonprez_reference(n, ratio).unwrap();
        assert_json_close(
            &json!(reference),
            &case["reference"],
            1e-12,
            &format!("ladder reference {n} {ratio}"),
        );
    }

    for case in m["reis"].as_array().unwrap() {
        let h = case["hOverL"].as_f64().unwrap();
        assert_json_close(
            &config_json(&reis_2021_config(h, REIS_2021.diameter).unwrap()),
            &case["steady"][0],
            0.0,
            &format!("reis {h}"),
        );
        let hp = reis_2021_hagen_poiseuille(h, REIS_2021.diameter);
        let w = case["hagenPoiseuille"].as_f64().unwrap();
        assert!((hp - w).abs() <= 1e-13 * w, "{hp} vs {w}");
    }

    for case in m["lee"].as_array().unwrap() {
        let bubble = case["bubble"].as_f64().unwrap();
        // The generator ran `lee2012(bubble, 1e-9, 50)`.
        assert_json_close(
            &config_json(&lee_2012_config(bubble, 1e-9, 50.0).unwrap()),
            &case["transient"][0],
            0.0,
            &format!("lee {bubble}"),
        );
        let s = lee_2012_setup(bubble, 50.0);
        assert!((s.t0 - case["t0"].as_f64().unwrap()).abs() <= 1e-15 * s.t0);
        assert!((s.t_step - case["tStep"].as_f64().unwrap()).abs() <= 1e-15 * s.t_step);
    }
}
