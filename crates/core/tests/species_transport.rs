//! Port of `speciesTransport.test.ts`: species transport without reactions.

use openflume_core::math::DetMath;

mod support;

use openflume_core::components::Orifice;
use openflume_core::js_compat::js_round;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient_json};

fn steady_cfg(species: Value, nodes: Value, branches: Value) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": species,
        "nodes": nodes,
        "branches": branches,
    })
}

fn orif(id: &str, f: &str, t: &str, a: f64) -> Value {
    json!({ "id": id, "from": f, "to": t, "component": { "type": "orifice", "area": a, "cd": 0.6 } })
}

fn n2_o2() -> Value {
    json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032], "cp": [1040, 920] })
}

#[test]
fn pure_mixing_junction_outlet_composition_is_flow_weighted_average_within_1e_6() {
    let (p, dp, a) = (2e5, 1e4, 0.001);
    let c = cfg(steady_cfg(
        n2_o2(),
        json!([
            { "id": "in1", "type": "boundary", "pressure": p + dp, "temperature": 300, "massFractions": { "N2": 1.0, "O2": 0.0 } },
            { "id": "in2", "type": "boundary", "pressure": p + dp, "temperature": 300, "massFractions": { "N2": 0.0, "O2": 1.0 } },
            { "id": "mix", "type": "internal", "pressure": p, "temperature": 300 },
            { "id": "out", "type": "boundary", "pressure": p - dp, "temperature": 300, "massFractions": { "N2": 0.5, "O2": 0.5 } }
        ]),
        json!([
            orif("b1", "in1", "mix", a),
            orif("b2", "in2", "mix", a),
            orif("b3", "mix", "out", 2.0 * a)
        ]),
    ));
    assert!(validate_network(&c).is_empty());
    let res = steady(&c);
    assert!(res.converged);
    let (m1, m2) = (res.branches["b1"].mdot, res.branches["b2"].mdot);
    let y = res.nodes["mix"].mass_fractions.as_ref().unwrap();
    assert!((y["N2"] - m1 / (m1 + m2)).abs() < 1e-6);
    assert!((y["O2"] - m2 / (m1 + m2)).abs() < 1e-6);
}

#[test]
fn transport_with_no_reaction_is_conservative_species_mass_flux_in_equals_out_within_1e_9_relative()
{
    let (p, dp, a) = (2e5, 1e4, 0.001);
    let res = steady(&cfg(steady_cfg(
        n2_o2(),
        json!([
            { "id": "in", "type": "boundary", "pressure": p + dp, "temperature": 300, "massFractions": { "N2": 0.8, "O2": 0.2 } },
            { "id": "m1", "type": "internal", "pressure": p, "temperature": 300 },
            { "id": "m2", "type": "internal", "pressure": p - dp / 2.0, "temperature": 300 },
            { "id": "out", "type": "boundary", "pressure": p - dp, "temperature": 300, "massFractions": { "N2": 0.8, "O2": 0.2 } }
        ]),
        json!([
            orif("b1", "in", "m1", a),
            orif("b2", "m1", "m2", a),
            orif("b3", "m2", "out", a)
        ]),
    )));
    assert!(res.converged);
    let (mi, mo) = (res.branches["b1"].mdot, res.branches["b3"].mdot);
    let yout = res.nodes["m2"].mass_fractions.as_ref().unwrap();
    for (sp, yin) in [("N2", 0.8), ("O2", 0.2)] {
        let fin = mi * yin;
        let fout = mo * yout[sp];
        assert!((fin - fout).abs() / fin.abs().max(1e-12) < 1e-9, "{sp}");
    }
}

#[test]
fn transient_species_residence_time_step_change_inlet_gives_exponential_within_1_percent() {
    let (r, t, p, v, a, dp) = (287.0, 300.0, 2e5, 0.01, 0.001, 50000.0);
    let rho = p / (r * t);
    let mdot = Orifice::new(a, 0.6).mass_flow(p, p - dp, t, r, 1.4);
    let tau = (rho * v) / mdot;
    let dt = tau / 50.0;
    let res = transient_json(json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": 3.0 * tau, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": n2_o2(),
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": p + dp, "temperature": t, "massFractions": { "N2": 1.0, "O2": 0.0 } },
            { "id": "tank", "type": "internal", "pressure": p, "temperature": t, "volume": v, "massFractions": { "N2": 0.5, "O2": 0.5 } },
            { "id": "out", "type": "boundary", "pressure": p - dp, "temperature": t, "massFractions": { "N2": 1.0, "O2": 0.0 } }
        ],
        "branches": [orif("o1", "in", "tank", a), orif("o2", "tank", "out", a)]
    }));
    let analytical = |tt: f64| 1.0 + (0.5 - 1.0) * (-tt / tau).dexp();
    let y = &res.nodes["tank"].mass_fractions.as_ref().unwrap()["N2"];
    let i1 = js_round(tau / dt) as usize;
    let i3 = js_round(3.0 * tau / dt) as usize;
    assert!((y[i1] - analytical(tau)).abs() < 0.01);
    assert!((y[i3] - analytical(3.0 * tau)).abs() < 0.01);
}

#[test]
fn mixture_density_responds_correctly_to_composition_change_n2_vs_he() {
    let single = |name: &str, mw: f64, cp: f64| {
        let y = json!({ name: 1.0 });
        steady(&cfg(steady_cfg(
            json!({ "names": [name], "molecularWeights": [mw], "cp": [cp] }),
            json!([
                { "id": "A", "type": "boundary", "pressure": 1e5, "temperature": 300, "massFractions": y },
                { "id": "B", "type": "boundary", "pressure": 1e5, "temperature": 300, "massFractions": y }
            ]),
            json!([orif("b1", "A", "B", 0.001)]),
        )))
    };
    let n2 = single("N2", 0.028, 1040.0);
    let he = single("He", 0.004, 5193.0);
    assert!(n2.converged && he.converged);
    assert_close!(
        n2.nodes["A"].density / he.nodes["A"].density,
        0.028 / 0.004,
        2
    );
}

#[test]
fn mixing_junction_energy_balance_uses_mixture_cp_not_the_carriers() {
    let (p, dp, a) = (2e5, 1e4, 0.001);
    let (t_hot, t_cold, cp_hot, cp_cold) = (400.0, 300.0, 800.0, 2400.0);
    let c = cfg(steady_cfg(
        json!({ "names": ["HOT", "COLD"], "molecularWeights": [0.028, 0.028], "cp": [cp_hot, cp_cold] }),
        json!([
            { "id": "in1", "type": "boundary", "pressure": p + dp, "temperature": t_hot, "massFractions": { "HOT": 1.0, "COLD": 0.0 } },
            { "id": "in2", "type": "boundary", "pressure": p + dp, "temperature": t_cold, "massFractions": { "HOT": 0.0, "COLD": 1.0 } },
            { "id": "mix", "type": "internal", "pressure": p, "temperature": t_cold },
            { "id": "out", "type": "boundary", "pressure": p - dp, "temperature": t_cold, "massFractions": { "HOT": 0.5, "COLD": 0.5 } }
        ]),
        json!([
            orif("b1", "in1", "mix", a),
            orif("b2", "in2", "mix", a),
            orif("b3", "mix", "out", 2.0 * a)
        ]),
    ));
    assert!(validate_network(&c).is_empty());
    let res = steady(&c);
    assert!(res.converged);
    let (m1, m2) = (res.branches["b1"].mdot, res.branches["b2"].mdot);
    assert!(m1 > 0.0 && m2 > 0.0);
    let tmix = res.nodes["mix"].temperature;
    let ew = (m1 * cp_hot * t_hot + m2 * cp_cold * t_cold) / (m1 * cp_hot + m2 * cp_cold);
    let mw = (m1 * t_hot + m2 * t_cold) / (m1 + m2);
    assert!((tmix - ew).abs() < 0.05);
    assert!((ew - mw).abs() > 10.0);
    assert!((tmix - mw).abs() > 10.0);
    let y = res.nodes["mix"].mass_fractions.as_ref().unwrap();
    let cp_mix = y["HOT"] * cp_hot + y["COLD"] * cp_cold;
    let h_in = m1 * cp_hot * t_hot + m2 * cp_cold * t_cold;
    let h_out = res.branches["b3"].mdot * cp_mix * tmix;
    assert!((h_in - h_out).abs() / h_in.abs() < 1e-6);
}
