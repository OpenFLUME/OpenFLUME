//! Port of `src/ui/tests/sanity-examples.test.ts`: six closed-form sanity
//! networks (`examples/` builders `sanity-*`), each solved and compared with a
//! hand calculation.  Tolerances are the TypeScript ones.

use openflume_core::math::DetMath;

mod support;

use openflume_core::fluids::FluidModelExt;
use openflume_core::validate::validate_network;
use support::models::{builder, by_id, example, fluid_of, json, num, series};
use support::solve::{steady, transient};

const G: f64 = 9.80665;

#[test]
fn sanity_hydrostatic_column_node_pressures_follow_100_kpa_plus_rho_g_depth_within_10_pa_and_all_flows_are_zero()
 {
    let cfg = builder("sanity-hydrostatic-column");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = steady(&cfg);
    assert!(res.converged);

    let rho = fluid_of(&cfg).density(101325.0, 300.0).unwrap();
    let dp = rho * G * 2.5;
    let c = json(&cfg);
    let p_top = num(&by_id(&c["nodes"], "top")["pressure"]);
    let expected = [
        ("top", p_top),
        ("n1", p_top + dp),
        ("n2", p_top + dp * 2.0),
        ("n3", p_top + dp * 3.0),
        ("bot", p_top + dp * 4.0),
    ];
    for (id, p_exp) in expected {
        let p_act = res.nodes[id].pressure;
        assert!((p_act - p_exp).abs() < 10.0, "{id}: {p_act} vs {p_exp}");
    }
    for b in &cfg.branches {
        assert!(res.branches[&b.id].mdot.abs() < 1e-9, "{}", b.id);
    }
}

#[test]
fn sanity_50_50_flow_split_each_identical_parallel_pipe_carries_exactly_half_the_flow_source_rate()
{
    let cfg = builder("sanity-flow-split");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = steady(&cfg);
    assert!(res.converged);

    let c = json(&cfg);
    let fs = c["branches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["component"]["type"] == "flowSource")
        .unwrap();
    let half = num(&fs["component"]["massFlow"]) / 2.0;
    for b in c["branches"].as_array().unwrap() {
        if b["component"]["type"] == "pipe" {
            let id = b["id"].as_str().unwrap();
            assert!((res.branches[id].mdot - half).abs() < 0.001, "{id}");
        }
    }
}

#[test]
fn sanity_orifice_hand_calc_mdot_matches_cd_a_sqrt_2_rho_dp_within_0_5_percent() {
    let cfg = example("sanity-orifice-hand-calc");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = steady(&cfg);
    assert!(res.converged);

    let rho = fluid_of(&cfg).density(101325.0, 300.0).unwrap();
    let c = json(&cfg);
    let ob = c["branches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["component"]["type"] == "orifice")
        .unwrap();
    let cd = num(&ob["component"]["cd"]);
    let area = num(&ob["component"]["area"]);
    let p_in = num(&by_id(&c["nodes"], "in")["pressure"]);
    let p_out = num(&by_id(&c["nodes"], "out")["pressure"]);
    let expected = cd * area * (2.0 * rho * (p_in - p_out)).sqrt();
    let actual = res.branches[ob["id"].as_str().unwrap()].mdot;
    assert!(
        (actual - expected).abs() / expected < 0.005,
        "{actual} vs {expected}"
    );
}

#[test]
fn sanity_equal_t_mixing_outlet_temperature_equals_flow_weighted_mean_of_inlet_temperatures() {
    let cfg = builder("sanity-equal-t-mixing");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = steady(&cfg);
    assert!(res.converged);

    let c = json(&cfg);
    let m_hot = num(&by_id(&c["branches"], "hot_fs")["component"]["massFlow"]);
    let m_cold = num(&by_id(&c["branches"], "cold_fs")["component"]["massFlow"]);
    let t_hot = num(&by_id(&c["nodes"], "hot_in")["temperature"]);
    let t_cold = num(&by_id(&c["nodes"], "cold_in")["temperature"]);
    let cp = fluid_of(&cfg).cp(101325.0, 300.0).unwrap();
    let expected = (m_hot * cp * t_hot + m_cold * cp * t_cold) / ((m_hot + m_cold) * cp);
    let actual = res.nodes["mix"].temperature;
    assert!((actual - expected).abs() < 0.05, "{actual} vs {expected}");
}

#[test]
fn sanity_tank_equalization_both_tanks_converge_to_volume_weighted_mean_pressure_and_total_mass_is_conserved()
 {
    let cfg = builder("sanity-tank-equalization");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = transient(&cfg);
    assert!(res.converged);

    let c = json(&cfg);
    let (t1, t2) = (by_id(&c["nodes"], "tank1"), by_id(&c["nodes"], "tank2"));
    let (v1, v2) = (num(&t1["volume"]), num(&t2["volume"]));
    let (p1_0, p2_0) = (num(&t1["pressure"]), num(&t2["pressure"]));
    let p_eq = (p1_0 * v1 + p2_0 * v2) / (v1 + v2);

    let p1 = &res.nodes["tank1"].pressure;
    let p2 = &res.nodes["tank2"].pressure;
    assert!((p1.last().unwrap() - p_eq).abs() < 300.0);
    assert!((p2.last().unwrap() - p_eq).abs() < 300.0);

    let r = fluid_of(&cfg).gas_constant().expect("ideal gas R");
    let t0 = num(&t1["temperature"]);
    let m0 = (p1_0 * v1 + p2_0 * v2) / (r * t0);
    let (tt1, tt2) = (
        &res.nodes["tank1"].temperature,
        &res.nodes["tank2"].temperature,
    );
    let mut max_err = 0.0f64;
    for i in 0..res.times.len() {
        let m = p1[i] * v1 / (r * tt1[i]) + p2[i] * v2 / (r * tt2[i]);
        max_err = max_err.max(((m - m0) / m0).abs());
    }
    assert!(max_err < 0.001, "max mass error {max_err}");
}

#[test]
fn sanity_conduction_ladder_lumped_cooldown_interior_solids_reach_exact_linear_interpolants_and_lumped_node_follows_tau_within_1_percent()
 {
    let cfg = builder("sanity-conduction-ladder-cooldown");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = transient(&cfg);
    assert!(res.converged);
    let c = json(&cfg);
    let solid = |id: &str| by_id(&c["solidNodes"], id);
    let solids = res.solid_nodes.as_ref().unwrap();

    // (a) conduction ladder steady temperatures at the end of the run
    let amb_cold = num(&solid("amb_cold")["temperature"]);
    let amb_hot = num(&solid("amb_hot")["temperature"]);
    let ladder = ["s1", "s2", "s3"];
    let n_seg = (ladder.len() + 1) as f64;
    for (i, id) in ladder.iter().enumerate() {
        let expected = amb_cold + ((i + 1) as f64 / n_seg) * (amb_hot - amb_cold);
        let actual = *solids[*id].temperature.last().unwrap();
        assert!(
            (actual - expected).abs() < 0.01,
            "{id}: {actual} vs {expected}"
        );
    }

    // (b) lumped-capacitance cooldown
    let cool = solid("solid_cool");
    let (m, cp) = (num(&cool["mass"]), num(&cool["cp"]));
    let conv = by_id(&c["conductors"], "c_conv");
    let h_a = num(&conv["type"]["h"]) * num(&conv["type"]["area"]);
    let tau = m * cp / h_a;
    let t_f = num(&by_id(&c["nodes"], "stream")["temperature"]);
    let t_0 = num(&cool["temperature"]);
    for t in [tau, 3.0 * tau] {
        let idx = series(&json(&res.times))
            .iter()
            .position(|&x| x == t)
            .unwrap_or_else(|| panic!("time {t} not on the grid"));
        let expected = t_f + (t_0 - t_f) * (-t / tau).dexp();
        let actual = solids["solid_cool"].temperature[idx];
        assert!(
            (actual - expected).abs() / expected < 0.01,
            "t={t}: {actual} vs {expected}"
        );
    }
}
