//! Species transport without reactions.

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

type Transient = openflume_core::schema::TransientResult;
type SteadyResult = openflume_core::schema::SteadyResult;

/// Inventory of species `sp` in node `id` of volume `v` at record `i`:
/// ρ·V·Y \[kg\].
fn species_mass(res: &Transient, id: &str, v: f64, sp: &str, i: usize) -> f64 {
    let n = &res.nodes[id];
    n.density[i] * v * n.mass_fractions.as_ref().unwrap()[sp][i]
}

fn y_series<'a>(res: &'a Transient, id: &str, sp: &str) -> &'a [f64] {
    &res.nodes[id].mass_fractions.as_ref().unwrap()[sp]
}

/// ∫ ṁ·Y dt through branch `id` by the backward-Euler rule the solver
/// integrates with: record i ≥ 1 carries the end-of-step flow of step i, and
/// `y(i)` the composition it carries \[kg\].
fn carried(res: &Transient, id: &str, dt: f64, y: impl Fn(usize) -> f64) -> f64 {
    let mdot = &res.branches[id].mdot;
    (1..mdot.len()).map(|i| mdot[i] * y(i) * dt).sum()
}

/// Every record's mass fractions sum to 1 within 1e-12: the species update
/// conserves each species, so ΣY = 1 holds to rounding without a
/// renormalization.
fn assert_sum_y_is_one(res: &Transient, id: &str) {
    let mf = res.nodes[id].mass_fractions.as_ref().unwrap();
    let n = mf.values().next().unwrap().len();
    for i in 0..n {
        let s: f64 = mf.values().map(|y| y[i]).sum();
        assert!((s - 1.0).abs() < 1e-12, "{id} record {i}: ΣY = {s}");
    }
}

/// The fraction of the throughput a transient step may leave unbalanced in
/// a node's mass row at tolerance 1e-9: the node-mass certification bar,
/// tol·1e3 (`masses_settled`).  Species conserved by the update inherit it
/// and nothing more.
const MASS_GATE_AT_TOL_1E_9: f64 = 1e-6;

/// Per step, node `id`'s species-k balance residual is Y_k^{n+1} times its
/// mass-balance residual: the species update adds no imbalance of its own.
/// `branches` are (branch, from, to); the carried composition is the
/// upwind node's end-of-step record.  Bar: 1e-12 of the larger of the
/// throughput and the content rate ρV/Δt, the rounding of the storage
/// difference.
fn assert_species_rows_follow_the_mass_row(
    res: &Transient,
    id: &str,
    v: f64,
    dt: f64,
    branches: &[(&str, &str, &str)],
) {
    let node = &res.nodes[id];
    let mf = node.mass_fractions.as_ref().unwrap();
    for i in 1..res.times.len() {
        let mut net = 0.0;
        let mut throughput = 0.0;
        for &(b, _, to) in branches {
            let mdot = res.branches[b].mdot[i];
            net += if to == id { mdot } else { -mdot };
            throughput += mdot.abs();
        }
        let r_mass = (node.density[i] - node.density[i - 1]) * v / dt - net;
        let scale = throughput.max(node.density[i - 1] * v / dt);
        for (sp, y) in mf {
            let mut carried = 0.0;
            for &(b, from, to) in branches {
                let mdot = res.branches[b].mdot[i];
                let upwind = if mdot >= 0.0 { from } else { to };
                let y_up = res.nodes[upwind].mass_fractions.as_ref().unwrap()[sp][i];
                carried += if to == id { mdot * y_up } else { -mdot * y_up };
            }
            let r_k = (node.density[i] * y[i] - node.density[i - 1] * y[i - 1]) * v / dt - carried;
            assert!(
                (r_k - y[i] * r_mass).abs() < 1e-12 * scale,
                "{id} step {i} {sp}: species residual {r_k:e} vs Y·mass residual {:e} kg/s",
                y[i] * r_mass
            );
        }
    }
}

/// The species-mass fill of the 0.5.3 mixing-tank study: a 10 L tank of N₂
/// at 1 bar and 300 K filled with O₂ from 3 bar through a 1 mm² orifice
/// (cd 0.6) for 2 s.
fn o2_fill(dt: f64) -> Transient {
    transient_json(json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": 2.0, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1.0 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": n2_o2(),
        "nodes": [
            { "id": "src", "type": "boundary", "pressure": 3e5, "temperature": 300, "massFractions": { "N2": 0.0, "O2": 1.0 } },
            { "id": "tank", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 0.01, "massFractions": { "N2": 1.0, "O2": 0.0 } }
        ],
        "branches": [orif("o", "src", "tank", 1e-6)]
    }))
}

/// Filling an N₂ tank with O₂ keeps every species: the O₂ in the tank equals
/// the O₂ the orifice carried in, and the N₂ inventory does not change.
/// Reference: the species balance itself, ∫ṁ·Y_O₂ dt with Y_O₂ = 1 at the
/// source, to the node-mass certification bar of the steps
/// (MASS_GATE_AT_TOL_1E_9 of the throughput), and per step the species rows
/// follow the mass row to rounding.  The step-end-mass update this replaces lost 3.6e-4 (dt 0.01 s) and
/// 3.6e-3 (dt 0.1 s) of the O₂ and grew the N₂ by 3.2e-7 and 3.2e-6 kg.
#[test]
fn filling_an_n2_tank_with_o2_conserves_each_species() {
    let v = 0.01;
    for dt in [0.01, 0.1] {
        let res = o2_fill(dt);
        assert!(res.converged, "dt {dt}");
        let last = res.times.len() - 1;
        let o2_in = carried(&res, "o", dt, |_| 1.0);
        assert!(o2_in > 8e-4, "dt {dt}: {o2_in} kg carried in");
        let d_o2 =
            species_mass(&res, "tank", v, "O2", last) - species_mass(&res, "tank", v, "O2", 0);
        let d_n2 =
            species_mass(&res, "tank", v, "N2", last) - species_mass(&res, "tank", v, "N2", 0);
        assert!(
            ((d_o2 - o2_in) / o2_in).abs() < MASS_GATE_AT_TOL_1E_9,
            "dt {dt}: O2 {d_o2} kg vs {o2_in} kg in"
        );
        assert!(
            (d_n2 / o2_in).abs() < MASS_GATE_AT_TOL_1E_9,
            "dt {dt}: N2 changed by {d_n2} kg"
        );
        assert_sum_y_is_one(&res, "tank");
    }
}

/// A tank of 30 % O₂ in N₂ draining to 1 bar loses each species in
/// proportion and keeps its composition.  Reference: ∫ṁ·Y_k dt at the
/// tank's own composition to the node-mass certification bar, the species
/// rows following the mass row per step, and Y_O₂ = 0.3 within 1e-12.
#[test]
fn a_draining_tank_keeps_its_composition_and_loses_each_species_with_the_outflow() {
    let (v, dt) = (0.01, 0.05);
    let res = transient_json(json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": 2.0, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1.0 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": n2_o2(),
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 3e5, "temperature": 300, "volume": v, "massFractions": { "N2": 0.7, "O2": 0.3 } },
            { "id": "sink", "type": "boundary", "pressure": 1e5, "temperature": 300, "massFractions": { "N2": 1.0, "O2": 0.0 } }
        ],
        "branches": [orif("o", "tank", "sink", 1e-6)]
    }));
    assert!(res.converged);
    let last = res.times.len() - 1;
    let total_out = carried(&res, "o", dt, |_| 1.0);
    assert!(total_out > 1e-4, "{total_out} kg drained");
    for sp in ["N2", "O2"] {
        let y = y_series(&res, "tank", sp);
        let out = carried(&res, "o", dt, |i| y[i]);
        let d = species_mass(&res, "tank", v, sp, last) - species_mass(&res, "tank", v, sp, 0);
        assert!(
            ((d + out) / total_out).abs() < MASS_GATE_AT_TOL_1E_9,
            "{sp}: {d} kg vs {out} kg out"
        );
    }
    for y in y_series(&res, "tank", "O2") {
        assert!((y - 0.3).abs() < 1e-12, "Y_O2 = {y}");
    }
    assert_species_rows_follow_the_mass_row(&res, "tank", v, dt, &[("o", "tank", "sink")]);
    assert_sum_y_is_one(&res, "tank");
}

/// N₂ and O₂ feeds meet at a tee that feeds a tank vented to a sink.  Over
/// the whole network each species balances: the change of its inventory in
/// tee and tank equals what the feeds carried in less what the vent carried
/// out at the tank's composition.  The tee's outflow is the tank's inflow at
/// the same composition, which holds only if the update is implicit across
/// nodes.  Reference: the species balance, to the node-mass certification
/// bar, and per step and node the species rows following the mass row.
#[test]
fn a_mixing_tee_feeding_a_tank_conserves_each_species_over_the_network() {
    let (v_tee, v_tank, dt) = (1e-4, 0.01, 0.02);
    let res = transient_json(json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": 1.0, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1.0 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": n2_o2(),
        "nodes": [
            { "id": "n2", "type": "boundary", "pressure": 4e5, "temperature": 300, "massFractions": { "N2": 1.0, "O2": 0.0 } },
            { "id": "o2", "type": "boundary", "pressure": 3.5e5, "temperature": 300, "massFractions": { "N2": 0.0, "O2": 1.0 } },
            { "id": "tee", "type": "internal", "pressure": 2e5, "temperature": 300, "volume": v_tee, "massFractions": { "N2": 0.5, "O2": 0.5 } },
            { "id": "tank", "type": "internal", "pressure": 1.5e5, "temperature": 300, "volume": v_tank, "massFractions": { "N2": 0.2, "O2": 0.8 } },
            { "id": "sink", "type": "boundary", "pressure": 1e5, "temperature": 300, "massFractions": { "N2": 1.0, "O2": 0.0 } }
        ],
        "branches": [
            orif("f1", "n2", "tee", 1e-6),
            orif("f2", "o2", "tee", 1e-6),
            orif("t", "tee", "tank", 2e-6),
            orif("vent", "tank", "sink", 1e-6)
        ]
    }));
    assert!(res.converged);
    let last = res.times.len() - 1;
    let throughput = carried(&res, "f1", dt, |_| 1.0) + carried(&res, "f2", dt, |_| 1.0);
    assert!(throughput > 1e-4, "{throughput} kg fed");
    for (sp, feed) in [("N2", "f1"), ("O2", "f2")] {
        let y_tank = y_series(&res, "tank", sp);
        let inflow = carried(&res, feed, dt, |_| 1.0);
        let outflow = carried(&res, "vent", dt, |i| y_tank[i]);
        let inventory =
            |i| species_mass(&res, "tee", v_tee, sp, i) + species_mass(&res, "tank", v_tank, sp, i);
        let d = inventory(last) - inventory(0);
        assert!(
            ((d - (inflow - outflow)) / throughput).abs() < MASS_GATE_AT_TOL_1E_9,
            "{sp}: {d} kg vs {inflow} in, {outflow} out"
        );
    }
    let tee = [
        ("f1", "n2", "tee"),
        ("f2", "o2", "tee"),
        ("t", "tee", "tank"),
    ];
    assert_species_rows_follow_the_mass_row(&res, "tee", v_tee, dt, &tee);
    let tank = [("t", "tee", "tank"), ("vent", "tank", "sink")];
    assert_species_rows_follow_the_mass_row(&res, "tank", v_tank, dt, &tank);
    assert_sum_y_is_one(&res, "tee");
    assert_sum_y_is_one(&res, "tank");
}

/// Washout of a well-mixed tank at constant mass and throughput: species A
/// replaces B through a tank whose feed and vent carry ṁ.  Two species of
/// equal molecular weight and cp keep ρ, and with it ṁ, constant once the
/// tank starts at the steady pressure.  Reference: the perfectly mixed
/// vessel, Y_A(t) = 1 − e^{−t/τ}, τ = ρV/ṁ (Danckwerts, Chem. Eng. Sci. 2,
/// 1953, 1–13, the F-curve of a perfect mixer).  The backward-Euler
/// update reproduces its discrete solution Y_A^n = 1 − (1 + Δt/τ)^{−n} to
/// 1e-9; at Δt = τ/50 that differs from the exponential by at most
/// 3.7e-3 (the first-order error, bounded by 0.2·Δt/τ·max(x e^{−x})).
#[test]
fn a_well_mixed_tank_washes_out_as_the_perfect_mixer_closed_form() {
    let (p, dp, a, t, v) = (2e5, 5e4, 1e-5, 300.0, 0.01);
    let species =
        json!({ "names": ["A", "B"], "molecularWeights": [0.028, 0.028], "cp": [1040, 1040] });
    let nodes = |p_tank: f64| {
        json!([
            { "id": "in", "type": "boundary", "pressure": p + dp, "temperature": t, "massFractions": { "A": 1.0, "B": 0.0 } },
            { "id": "tank", "type": "internal", "pressure": p_tank, "temperature": t, "volume": v, "massFractions": { "A": 0.0, "B": 1.0 } },
            { "id": "out", "type": "boundary", "pressure": p - dp, "temperature": t, "massFractions": { "A": 0.0, "B": 1.0 } }
        ])
    };
    let branches = json!([orif("o1", "in", "tank", a), orif("o2", "tank", "out", a)]);
    let st = steady(&cfg(steady_cfg(
        species.clone(),
        nodes(p),
        branches.clone(),
    )));
    assert!(st.converged);
    let p_tank = st.nodes["tank"].pressure;
    let mdot = st.branches["o1"].mdot;
    let tau = st.nodes["tank"].density * v / mdot;
    let dt = tau / 50.0;
    let res = transient_json(json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": 3.0 * tau, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1.0 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": species,
        "nodes": nodes(p_tank),
        "branches": branches
    }));
    assert!(res.converged);
    let y = y_series(&res, "tank", "A");
    for (n, &yn) in y.iter().enumerate() {
        let discrete = 1.0 - (1.0 + dt / tau).dpowi(-(n as i32));
        let exact = 1.0 - (-res.times[n] / tau).dexp();
        assert!(
            (yn - discrete).abs() < 1e-9,
            "record {n}: {yn} vs {discrete}"
        );
        assert!((yn - exact).abs() < 3.7e-3, "record {n}: {yn} vs {exact}");
    }
    assert_sum_y_is_one(&res, "tank");
}

/// The species update shares no path with the `fuelAir` burner, whose fuel
/// is a mass source the species balance does not carry: species transport
/// requires an idealGas network, and the burner a thermallyPerfectGas one.
#[test]
fn species_transport_is_refused_with_a_fuel_air_burner() {
    let c = cfg(json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.1, "tolerance": 1e-8, "maxIterations": 300 },
        "fluid": { "model": "thermallyPerfectGas" },
        "fluids": { "products": { "model": "thermallyPerfectGas", "params": { "fuelAirRatio": 0.0 } } },
        "species": n2_o2(),
        "junctions": [{ "id": "burner", "node": "comb", "productFluid": "products",
            "inlets": [{ "branch": "feed", "role": "air" }],
            "model": { "type": "fuelAir", "fuelFlow": 0.2, "lowerHeatingValue": 43.0e6, "efficiency": 0.98 } }],
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 2.0e6, "temperature": 800.0 },
            { "id": "comb", "type": "internal", "pressure": 1.9e6, "temperature": 1500.0, "volume": 1e-2, "fluid": "products" },
            { "id": "out", "type": "boundary", "pressure": 1.5e6, "temperature": 1500.0, "fluid": "products" }
        ],
        "branches": [
            { "id": "feed", "from": "in", "to": "comb", "component": { "type": "orifice", "area": 4.0e-3, "cd": 1.0 } },
            { "id": "exit", "from": "comb", "to": "out", "component": { "type": "orifice", "area": 1.2e-2, "cd": 1.0 } }
        ]
    }));
    let issues = validate_network(&c);
    assert!(
        issues.iter().any(|i| i
            .to_string()
            .contains("Species transport is only supported for idealGas")),
        "{issues:?}"
    );
}

/// Feed, mixing node and sink of a steady N₂/O₂ network, with `feed` the
/// composition of the feed and the sink (absent when `None`).  The mixing
/// node gives none, so it takes the feed's composition only through the
/// flow.
fn steady_single_feed(feed: Option<Value>) -> SteadyResult {
    let (p, dp, a) = (2e5, 1e4, 0.001);
    let node = |id: &str, kind: &str, p: f64| {
        let mut n = json!({ "id": id, "type": kind, "pressure": p, "temperature": 300 });
        if kind == "boundary"
            && let Some(f) = &feed
        {
            n["massFractions"] = f.clone();
        }
        n
    };
    let c = cfg(steady_cfg(
        n2_o2(),
        json!([
            node("in", "boundary", p + dp),
            node("mix", "internal", p),
            node("out", "boundary", p - dp)
        ]),
        json!([orif("b1", "in", "mix", a), orif("b2", "mix", "out", a)]),
    ));
    assert!(validate_network(&c).is_empty());
    let res = steady(&c);
    assert!(res.converged);
    res
}

/// A draining N₂/O₂ tank whose tank and sink give `y` (absent when `None`).
/// With no reaction a single-stream drain keeps the tank's initial
/// composition.
fn transient_drain(y: Option<Value>) -> Transient {
    let node = |id: &str, kind: &str, p: f64| {
        let mut n = json!({ "id": id, "type": kind, "pressure": p, "temperature": 300 });
        if kind == "internal" {
            n["volume"] = 0.01.into();
        }
        if let Some(f) = &y {
            n["massFractions"] = f.clone();
        }
        n
    };
    let res = transient_json(json!({
        "settings": { "mode": "transient", "dt": 0.05, "endTime": 0.5, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1.0 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "species": n2_o2(),
        "nodes": [node("tank", "internal", 3e5), node("sink", "boundary", 1e5)],
        "branches": [orif("o", "tank", "sink", 1e-6)]
    }));
    assert!(res.converged);
    res
}

/// A `massFractions` map that names only O₂ makes the node pure O₂: a
/// species the map leaves out has mass fraction 0, the first species
/// included.  Reference: the given composition itself, Y_O₂ = 1 within
/// 1e-12 at the feed and at the mixing node it alone supplies.  Defaulting
/// the omitted N₂ to 1 gave Y_O₂ = 0.5 after normalization.
#[test]
fn a_steady_mass_fraction_map_naming_only_o2_makes_the_feed_pure_o2() {
    let res = steady_single_feed(Some(json!({ "O2": 1.0 })));
    for id in ["in", "mix"] {
        let y = res.nodes[id].mass_fractions.as_ref().unwrap();
        assert!((y["O2"] - 1.0).abs() < 1e-12, "{id}: Y_O2 = {}", y["O2"]);
        assert!(y["N2"].abs() < 1e-12, "{id}: Y_N2 = {}", y["N2"]);
    }
}

/// The transient counterpart: a tank and sink given `{ "O2": 1 }` hold
/// Y_O₂ = 1 within 1e-12 at every record, t = 0 included.
#[test]
fn a_transient_mass_fraction_map_naming_only_o2_makes_the_tank_pure_o2() {
    let res = transient_drain(Some(json!({ "O2": 1.0 })));
    for id in ["tank", "sink"] {
        for y in y_series(&res, id, "O2") {
            assert!((y - 1.0).abs() < 1e-12, "{id}: Y_O2 = {y}");
        }
    }
    assert_sum_y_is_one(&res, "tank");
}

/// A node without `massFractions` is the first species of `species.names`
/// alone: Y_N₂ = 1 within 1e-12, steady and transient.
#[test]
fn a_node_without_mass_fractions_is_the_first_species() {
    let res = steady_single_feed(None);
    for id in ["in", "mix", "out"] {
        let y = res.nodes[id].mass_fractions.as_ref().unwrap();
        assert!((y["N2"] - 1.0).abs() < 1e-12, "{id}: Y_N2 = {}", y["N2"]);
    }
    let res = transient_drain(None);
    for id in ["tank", "sink"] {
        for y in y_series(&res, id, "N2") {
            assert!((y - 1.0).abs() < 1e-12, "{id}: Y_N2 = {y}");
        }
    }
}

/// A map that gives every species keeps its values whatever their order:
/// `{ "O2": 0.3, "N2": 0.7 }` is Y_O₂ = 0.3 within 1e-12, steady and
/// transient.
#[test]
fn a_mass_fraction_map_naming_every_species_keeps_its_values() {
    let y = json!({ "O2": 0.3, "N2": 0.7 });
    let res = steady_single_feed(Some(y.clone()));
    for id in ["in", "mix"] {
        let mf = res.nodes[id].mass_fractions.as_ref().unwrap();
        assert!((mf["O2"] - 0.3).abs() < 1e-12, "{id}: Y_O2 = {}", mf["O2"]);
    }
    let res = transient_drain(Some(y));
    for id in ["tank", "sink"] {
        for y in y_series(&res, id, "O2") {
            assert!((y - 0.3).abs() < 1e-12, "{id}: Y_O2 = {y}");
        }
    }
}
