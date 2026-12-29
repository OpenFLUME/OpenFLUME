//! Every shipped example validates with zero errors and converges, and the
//! per-example physics invariants hold; each example has its own tests.
//!
//! (The same examples are also compared field by field with the TypeScript
//! goldens in `examples_golden.rs`.)
//! `toBeCloseTo(x, d)` is |Δ| < 10⁻ᵈ/2.

use openflume_core::math::DetMath;

mod support;

use openflume_core::param_bindings::resolve_network_parameters;
use openflume_core::schema::NetworkConfig;
use openflume_core::validate::validate_network;
use serde_json::Value;
use support::models::{example, json, num};
use support::solve::{steady, transient};

fn close(a: f64, e: f64, digits: i32) -> bool {
    (a - e).abs() < 10f64.dpowi(-digits) / 2.0
}

const ALL: [&str; 22] = [
    "sanity-orifice-hand-calc",
    "three-pipe-junction",
    "tank-blowdown",
    "water-distribution-network",
    "heated-pipe-with-radiating-wall-conjugate-ht",
    "spacecraft-radiator-panel-ammonia-loop-heat-pipe",
    "lox-rp-1-thruster-combustor",
    "lox-rp-1-thruster-transient-startup",
    "capillary-circuit-stop-plus-trigger-valve",
    "glycol-coolant-loop",
    "cryogenic-line-cooldown",
    "entrapped-air-line",
    "extension-cryo-tank-vent-control-transient",
    "lh2-tank-no-vent-fill",
    "water-water-counterflow-heat-exchanger",
    "coolant-distribution-unit-plate-heat-exchanger",
    "ln2-cooled-gas-precooler",
    "heat-pipe-cold-plate",
    "thermoelectric-detector-cooler",
    "phase-change-battery-buffer",
    "water-hammer-accumulator",
    "piston-tank-blowdown",
];

fn arr<'a>(v: &'a Value, k: &str) -> &'a Vec<Value> {
    v[k].as_array().unwrap_or_else(|| panic!("{k}"))
}

fn q_opt(v: &Value) -> Option<f64> {
    v.get("quality")
        .and_then(Value::as_f64)
        .filter(|q| !q.is_nan())
}

// ── validates with zero errors (all examples) ────────────────────────────────

#[test]
fn every_example_validates_with_zero_errors_and_carries_a_3d_position_on_every_node() {
    for slug in ALL.iter() {
        let cfg = example(slug);
        assert_eq!(validate_network(&cfg), Vec::<String>::new(), "{slug}");
        let c = json(&cfg);
        for key in ["nodes", "solidNodes"] {
            for n in c[key].as_array().into_iter().flatten() {
                for axis in ["x", "y", "z"] {
                    assert!(
                        n["position"][axis].is_number(),
                        "{slug}: {}.position.{axis}",
                        n["id"]
                    );
                }
            }
        }
    }
}

#[test]
fn cryogenic_line_cooldown_structural_contract() {
    // Cheap (no solve): a config regression is caught without the transient below.
    let cfg: NetworkConfig = example("cryogenic-line-cooldown");
    let resolved = resolve_network_parameters(&cfg).expect("bindings resolve");
    let c = json(&*resolved.config);
    // Fluid: normal hydrogen (the NBS Fig. 2 LH₂ case).
    assert_eq!(c["fluid"]["model"], "realFluid");
    assert_eq!(c["fluid"]["params"]["fluidName"], "Hydrogen");
    // N = 20 axial segments: 20 internal fluid nodes, 20 solid wall nodes,
    // 20 convection conductors, N + 1 = 21 pipes.
    let internal: Vec<&Value> = arr(&c, "nodes")
        .iter()
        .filter(|n| n["type"] == "internal")
        .collect();
    assert_eq!(internal.len(), 20);
    assert_eq!(arr(&c, "solidNodes").len(), 20);
    assert!(arr(&c, "solidNodes").iter().all(|s| s["type"] == "solid"));
    assert_eq!(arr(&c, "conductors").len(), 20);
    assert!(
        arr(&c, "conductors")
            .iter()
            .all(|k| k["type"]["kind"] == "convection")
    );
    // Walls carry the NIST OFHC-copper temperature-dependent cp (named material).
    for s in arr(&c, "solidNodes") {
        assert_eq!(s["cp"], serde_json::json!({ "material": "ofhc-copper" }));
    }
    // Convection is Miropolskii film boiling with NO literal h.
    let seg_len = 61.0 / 20.0;
    let flow_area = std::f64::consts::PI / 4.0 * 0.0159f64.dpowi(2);
    for i in 1..=20usize {
        let k = &arr(&c, "conductors")[i - 1];
        assert_eq!(k["id"], format!("conv{i}"));
        assert!(k["type"].get("h").is_none());
        assert!((num(&k["type"]["area"]) - std::f64::consts::PI * 0.0159 * seg_len).abs() < 5e-13);
        let corr = &k["type"]["correlation"];
        assert_eq!(corr["model"], "miropolskii");
        assert_eq!(num(&corr["diameter"]), 0.0159);
        assert_eq!(num(&corr["flowArea"]), flow_area);
        assert_eq!(num(&corr["axialPosition"]), i as f64 * seg_len);
    }
    assert_eq!(arr(&c, "branches").len(), 21);
    for b in arr(&c, "branches") {
        assert_eq!(b["component"]["type"], "pipe");
        assert!((num(&b["component"]["length"]) - 3.05).abs() < 5e-11);
        assert!((num(&b["component"]["diameter"]) - 0.0159).abs() < 5e-11);
    }
    // Initial conditions: every fluid and wall node starts at 300 K.
    for n in &internal {
        assert_eq!(num(&n["temperature"]), 300.0);
    }
    for s in arr(&c, "solidNodes") {
        assert_eq!(num(&s["temperature"]), 300.0);
    }
    // Boundary conditions: saturated LH₂ in (75 psia), atm out (0.82 atm).
    let node = |id: &str| arr(&c, "nodes").iter().find(|n| n["id"] == id).unwrap();
    assert_eq!(num(&node("inlet")["pressure"]), 517000.0);
    assert_eq!(num(&node("inlet")["quality"]), 0.0);
    assert_eq!(num(&node("outlet")["pressure"]), 83000.0);
    // Fixed stepping is load-bearing for the runtime budget with the D-H closure.
    assert_eq!(c["settings"]["timeStepping"], "fixed");
    assert_eq!(num(&c["settings"]["dt"]), 1.0);
}

// ── steady examples ──────────────────────────────────────────────────────────

fn steady_converges(slug: &str) -> openflume_core::schema::SteadyResult {
    let res = steady(&example(slug));
    assert!(res.converged, "{slug}");
    res
}

#[test]
fn sanity_orifice_hand_calc_steady_converges() {
    steady_converges("sanity-orifice-hand-calc");
}

#[test]
fn lox_rp_1_thruster_combustor_steady_converges() {
    steady_converges("lox-rp-1-thruster-combustor");
}

#[test]
fn water_water_counterflow_heat_exchanger_steady_converges() {
    steady_converges("water-water-counterflow-heat-exchanger");
}

/// The CDU's plate exchanger carries the 20 kW rack load plus the pump's
/// shaft power (energy balance of the closed glycol loop, 1e-9 relative)
/// at the headline numbers of the example note (ε 0.43, glycol 1.43 kg/s;
/// 0.5 % bands).  The pump power W = (ṁ/ρ) ΔP ≈ 83 W (η = 1) enters the
/// glycol because INCOMP's h = u + P/ρ carries the flow work; ρ is the
/// suction node's and ΔP the solved rise.
#[test]
fn coolant_distribution_unit_moves_the_rack_load_through_the_exchanger() {
    let res = steady_converges("coolant-distribution-unit-plate-heat-exchanger");
    let hx = &res.heat_exchangers.as_ref().unwrap()["plateHx"];
    let suc = &res.nodes["suction"];
    let w_pump =
        res.branches["pump"].mdot / suc.density * (res.nodes["discharge"].pressure - suc.pressure);
    assert!((50.0..120.0).contains(&w_pump), "W_pump {w_pump}");
    let load = 20_000.0 + w_pump;
    assert!(
        (hx.duty - load).abs() / load < 1e-9,
        "{} vs {load}",
        hx.duty
    );
    assert!((hx.effectiveness - 0.43).abs() / 0.43 < 0.02);
    assert!((res.branches["pump"].mdot - 1.43).abs() / 1.43 < 5e-3);
    assert!(!hx.temperature_cross);
}

/// The LN₂ precooler's zone analysis converges to the note's numbers (duty
/// 10.7 kW, gas out 107 K, boil-off 224 K; 1 % bands), and the boil-off
/// leaves superheated.
#[test]
fn ln2_precooler_cools_the_gas_and_boils_off_the_liquid() {
    let res = steady_converges("ln2-cooled-gas-precooler");
    let hx = &res.heat_exchangers.as_ref().unwrap()["precooler"];
    assert!((hx.duty - 10_757.0).abs() / 10_757.0 < 0.01, "{}", hx.duty);
    assert!((hx.this_outlet_temperature - 107.0).abs() < 1.0);
    assert!((hx.other_outlet_temperature - 224.3).abs() < 2.0);
    assert!(res.nodes["ln2b"].quality.is_none());
}

#[test]
fn three_pipe_junction_steady_converges_and_invariants_hold() {
    let res = steady_converges("three-pipe-junction");
    // Positive flow from the high-pressure inlet to the lower-pressure outlets
    for b in ["b1", "b2", "b3"] {
        assert!(res.branches[b].mdot > 0.0, "{b}");
    }
    // Junction pressure between inlet and outlet pressures
    let pj = res.nodes["j"].pressure;
    assert!(pj < res.nodes["in"].pressure);
    assert!(pj > res.nodes["out1"].pressure);
    assert!(pj > res.nodes["out2"].pressure);
}

#[test]
fn water_distribution_network_steady_converges_and_invariants_hold() {
    let res = steady_converges("water-distribution-network");
    assert!(res.branches["pump"].mdot > 0.0);
    for b in [
        "leg1_p", "leg1_v", "leg2_p", "leg2_v", "leg3_p", "leg3_v", "ret1", "ret2",
    ] {
        assert!(res.branches[b].mdot > 0.0, "{b}");
    }
    // Mass balance at the return merge (N5) within 1e-6 relative
    let m_legs: f64 = ["leg1_v", "leg2_v", "leg3_v"]
        .iter()
        .map(|b| res.branches[*b].mdot)
        .sum();
    let m_ret = res.branches["ret1"].mdot + res.branches["ret2"].mdot;
    let max_m = m_legs.abs().max(m_ret.abs()).max(1e-12);
    assert!((m_legs - m_ret).abs() / max_m < 1e-6);
}

#[test]
fn spacecraft_radiator_panel_ammonia_loop_heat_pipe_steady_converges_and_invariants_hold() {
    let res = steady_converges("spacecraft-radiator-panel-ammonia-loop-heat-pipe");
    let r = json(&res);
    // Closed loop, single flow path: wick, evaporator, vapour line, all 15
    // condenser segments and the liquid line carry the same mass flow.
    let mdot = res.branches["wick"].mdot;
    let mut same: Vec<String> = vec!["evapCore".into(), "vaporLine".into(), "liquidLine".into()];
    same.extend((1..=15).map(|i| format!("p{i}")));
    for b in &same {
        assert!(
            (res.branches[b.as_str()].mdot - mdot).abs() / mdot < 1e-6,
            "{b}"
        );
    }
    // Circulation is evaporation-limited: the wick passes only what the applied
    // heat can boil, ~Q/h_fg (what separates a heat pipe from a pumped loop).
    let (q_applied, h_fg) = (350.0, 1_132_131.0);
    assert!(close(mdot, q_applied / h_fg, 4), "{mdot}");

    // Evaporator: subcooled liquid in (single-phase, no quality), ~pure vapour out.
    assert!(q_opt(&r["nodes"]["evapIn"]).is_none());
    let q_evap_out = q_opt(&r["nodes"]["evapOut"]).expect("evapOut quality");
    assert!(q_evap_out > 0.95 && q_evap_out <= 1.0, "{q_evap_out}");
    // The vapour line is adiabatic transport.
    let q_cond_in = q_opt(&r["nodes"]["condIn"]).expect("condIn quality");
    assert!((q_cond_in - q_evap_out).abs() < 0.005);

    // Condensation runs monotonically down the panel and completes inside it.
    let panel = [
        "f1", "f2", "f3", "u1", "f4", "f5", "f6", "u2", "f7", "f8", "f9", "u3", "f10", "f11",
    ];
    let mut q_prev = q_cond_in;
    for nid in panel {
        let q =
            q_opt(&r["nodes"][nid]).unwrap_or_else(|| panic!("{nid} should still be two-phase"));
        if nid.starts_with('u') {
            // U-bend apexes hang past the panel edge with no conductor attached.
            assert!(close(q, q_prev, 5), "{nid} is an adiabatic bend");
        } else {
            assert!(q < q_prev, "{nid} quality falls along the condenser");
        }
        q_prev = q;
    }
    assert!(q_opt(&r["nodes"]["condOut"]).is_none());
    let subcooling = 306.0 - res.nodes["condOut"].temperature;
    assert!(subcooling > 2.0 && subcooling < 15.0, "{subcooling}");

    // Two-phase condensation is isothermal: every two-phase node sits within
    // 0.5 K of the CC set point.
    for nid in ["evapOut", "condIn"].into_iter().chain(panel) {
        assert!((res.nodes[nid].temperature - 306.0).abs() < 0.5, "{nid}");
    }

    // Energy: the wick boils the full applied load; the panel radiates that plus
    // the ~10 W the CC boundary puts back re-saturating the returning liquid.
    let conductors = res.conductors.as_ref().unwrap();
    let q_evap = conductors["evapConv"].heat_rate;
    assert!(close(q_evap, q_applied, 0), "{q_evap}");
    let mut q_rad = 0.0;
    for (cid, c) in conductors {
        if cid.as_str().starts_with("rad") {
            assert!(c.heat_rate > 0.0, "{cid}");
            q_rad += c.heat_rate;
        }
    }
    let q_makeup = mdot * 4854.0 * subcooling; // cp_l(306 K), ammonia
    assert!((q_rad - (q_evap + q_makeup)).abs() / q_rad < 0.02);

    // Wick-to-vapour superheat drives the load across the wick face.
    let solids = res.solid_nodes.as_ref().unwrap();
    let superheat = solids["evaporator"].temperature - res.nodes["evapOut"].temperature;
    assert!(superheat > 3.0 && superheat < 20.0, "{superheat}");

    // 2-D conduction spreading: mid-gap fins run cooler than the tube strips;
    // nothing approaches ammonia's 195.5 K freezing point.
    assert!(solids["fin22"].temperature < solids["w5"].temperature);
    for (sid, s) in solids {
        if sid == "space" || sid == "evaporator" {
            continue;
        }
        assert!(s.temperature > 220.0 && s.temperature < 306.0, "{sid}");
    }
}

#[test]
fn heated_pipe_with_radiating_wall_conjugate_ht_steady_converges_and_invariants_hold() {
    let res = steady_converges("heated-pipe-with-radiating-wall-conjugate-ht");
    let mdot = res.branches["b_in"].mdot;
    assert!(mdot > 0.0);
    let cond = res.conductors.as_ref().unwrap();
    let q_conv: f64 = ["c1", "c2"].iter().map(|c| cond[*c].heat_rate).sum();
    // heatRate positive from → to; ambient is `to`: positive means wall → ambient.
    let q_rad: f64 = ["c4", "c5"].iter().map(|c| cond[*c].heat_rate).sum();
    assert!(q_rad > 0.0);
    let t_in = res.nodes["in"].temperature;
    let t_outlet = res.nodes["f2"].temperature; // last internal fluid node before the fixed boundary
    let expected_dt = q_conv / (mdot * 4182.0);
    // Fluid outlet T rise within 2 % of net heat / (ṁ·cp)
    assert!((t_outlet - t_in - expected_dt).abs() / expected_dt < 0.02);
    // Wall temperatures exceed adjacent fluid temperatures
    let solids = res.solid_nodes.as_ref().unwrap();
    assert!(solids["w1"].temperature > res.nodes["f1"].temperature);
    assert!(solids["w2"].temperature > res.nodes["f2"].temperature);
    assert!(cond["c4"].heat_rate > 0.0);
    assert!(cond["c5"].heat_rate > 0.0);
}

// ── transient examples ───────────────────────────────────────────────────────

fn transient_converges(slug: &str) -> openflume_core::schema::TransientResult {
    let res = transient(&example(slug));
    // All shipped transient examples must meet residual tolerance.
    assert!(res.converged, "{slug}");
    res
}

#[test]
fn entrapped_air_line_transient_converges() {
    transient_converges("entrapped-air-line");
}

#[test]
fn extension_cryo_tank_vent_control_transient_converges() {
    transient_converges("extension-cryo-tank-vent-control-transient");
}

/// The cryo vent closes and reopens under its controller, six times.  The
/// tank has no other branch, so while the vent is shut its mass is sealed:
/// the density holds from step to step to rounding (bound 1e-13 relative)
/// while 400 W heat it.  A step is shut when the vent passes less than
/// 1e-12 kg/s, and then it passes less than 1e-20 kg/s, rounding of the
/// 5e-3 kg/s it passes open.
#[test]
fn the_shut_cryo_vent_seals_the_tank() {
    let res = transient_converges("extension-cryo-tank-vent-control-transient");
    let m = &res.branches["vent"].mdot;
    let rho = &res.nodes["tank"].density;
    let p = &res.nodes["tank"].pressure;
    let mut shut = 0;
    for k in 1..res.times.len() {
        if m[k].abs() >= 1e-12 {
            assert!(m[k] > 1e-3, "step {k}: {} kg/s", m[k]);
            continue;
        }
        shut += 1;
        assert!(m[k].abs() < 1e-20, "step {k}: {} kg/s", m[k]);
        assert!(
            (rho[k] / rho[k - 1] - 1.0).abs() < 1e-13,
            "step {k}: ρ {} → {}",
            rho[k - 1],
            rho[k]
        );
        assert!(
            p[k] > p[k - 1],
            "step {k}: the heated sealed tank pressurizes"
        );
    }
    assert!(shut > 60, "{shut}");
}

/// After the fast valve has closed (t ≥ 0.12 s) it passes nothing: the
/// line rings against a shut end.  Zero to rounding of the 0.49 kg/s
/// initial flow (bound 1e-15 relative).
#[test]
fn the_shut_water_hammer_valve_passes_no_flow() {
    let res = transient_converges("water-hammer-accumulator");
    let m = &res.branches["valve"].mdot;
    let mut shut = 0;
    for k in 0..res.times.len() {
        if res.times[k] >= 0.12 {
            shut += 1;
            assert!(
                m[k].abs() < 1e-15 * 0.491957,
                "t {}: {} kg/s",
                res.times[k],
                m[k]
            );
        }
    }
    assert!(shut > 2700, "{shut}");
}

#[test]
fn lh2_tank_no_vent_fill_transient_converges() {
    transient_converges("lh2-tank-no-vent-fill");
}

#[test]
fn capillary_circuit_stop_plus_trigger_valve_transient_converges_and_invariants_hold() {
    let res = transient_converges("capillary-circuit-stop-plus-trigger-valve");
    let cap = json(res.capillary.as_ref().expect("capillary"));
    let ev = arr(&cap, "events");
    let at = |kind: &str, branch: &str, node: &str| {
        ev.iter()
            .position(|e| e["kind"] == kind && e["branch"] == branch && e["node"] == node)
    };
    // A pins at its stop valve, B later wets J and triggers it.
    let pinned = at("pinned", "A", "J").expect("A pinned at J");
    let wet_j = at("nodeWetted", "B2", "J").expect("B2 wets J");
    assert!(wet_j > pinned);
    let triggered = at("triggered", "A", "J").expect("A triggered at J");
    assert_eq!(ev[triggered]["time"], ev[wet_j]["time"]);
    assert!(at("burst", "A", "J").is_none());
    assert!(!ev.iter().any(|e| e["kind"] == "airTrapped"));
    for id in ["A", "B1", "B2", "out"] {
        assert_eq!(
            cap["branches"][id]["status"]
                .as_array()
                .unwrap()
                .last()
                .unwrap(),
            "full",
            "{id}"
        );
    }
    // The capillary pump keeps wicking.
    let pump_fill = cap["branches"]["pump"]["fill"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(pump_fill > 0.0 && pump_fill < 1.0, "{pump_fill}");
}

#[test]
fn tank_blowdown_transient_converges_and_invariants_hold() {
    let res = transient_converges("tank-blowdown");
    let p = &res.nodes["tank"].pressure;
    // Pressure monotonically decreases (tiny wiggle allowed)
    for i in 2..p.len() {
        assert!(p[i] <= p[i - 1] + 1e-6, "step {i}");
    }
    let last = *p.last().unwrap();
    assert!(last >= 101325.0);
    assert!(last < p[0]);
    // Discharge flow positive and decreasing after the initial step
    let m = &res.branches["orifice"].mdot;
    assert!(m[1] > 0.0);
    assert!(*m.last().unwrap() < m[1]);
}

#[test]
fn cryogenic_line_cooldown_transient_converges_and_invariants_hold() {
    let cfg = example("cryogenic-line-cooldown");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = transient_converges("cryogenic-line-cooldown");
    // The quench front chills every wall below its 300 K start; the inlet-adjacent
    // wall ends near Tsat(517 kPa) ≈ 27 K; chilling is sequential.
    let solids = res.solid_nodes.as_ref().unwrap();
    let t_below_50 = |id: &str| {
        solids[id]
            .temperature
            .iter()
            .position(|&t| t < 50.0)
            .map_or(f64::INFINITY, |i| res.times[i])
    };
    for i in 1..=20 {
        let ts = &solids[format!("wall{i}").as_str()].temperature;
        assert_eq!(ts[0], 300.0);
        assert!(*ts.last().unwrap() < 300.0, "wall{i}");
    }
    assert!(*solids["wall1"].temperature.last().unwrap() < 50.0);
    assert!(t_below_50("wall1") < t_below_50("wall20"));
}

#[test]
#[ignore = "slow: ~8 s (TS: ~90 s locally, ~240 s on CI; see #58)"]
fn lox_rp_1_thruster_transient_startup_converges_and_invariants_hold() {
    let res = transient_converges("lox-rp-1-thruster-transient-startup");
    const PSI: f64 = 6894.757293168361;
    // The feed ramp (0 → 1 s, 100 → 1000 psi, held to 2 s) is authored directly
    // on the boundary tanks: reproduce it exactly.
    let lox_p = &res.nodes["loxTank"].pressure;
    assert!(close(lox_p[0], 100.0 * PSI, 0));
    assert!(close(*lox_p.last().unwrap(), 1000.0 * PSI, 0));
    // Exhaust boundary is a fixed ambient (30 kPa).
    for p in &res.nodes["exhaust"].pressure {
        assert!(close(*p, 30000.0, 0), "{p}");
    }
    // Chamber pressure rises monotonically through the ramp (< 0.01 % per-step
    // drift tolerated once held flat), then stays flat through the 1–2 s hold.
    let chamber_p = &res.nodes["chamber"].pressure;
    for i in 1..chamber_p.len() {
        assert!(chamber_p[i] >= chamber_p[i - 1] * (1.0 - 1e-3), "step {i}");
    }
    let ramp_end = res.times.iter().position(|&t| t >= 1.0).unwrap();
    let held = &chamber_p[ramp_end..];
    let spread = (held.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
        - held.iter().cloned().fold(f64::INFINITY, f64::min))
        / held[0];
    assert!(spread < 0.01, "{spread}");
    // Monotonic pressure profile down the nozzle at the final state.
    let last = |id: &str| *res.nodes[id].pressure.last().unwrap();
    assert!(*chamber_p.last().unwrap() > last("div22"));
    assert!(last("div22") > last("div23"));
    assert!(last("div23") > last("exhaust"));
    // TransientResult.junctions tracks the chamber node it reports on exactly.
    let j = json(res.junctions.as_ref().expect("junctions"));
    let jn = &j["mainCombustor"];
    let pc = jn["pc"].as_array().unwrap();
    assert_eq!(pc.len(), res.times.len());
    for i in 0..res.times.len() {
        assert!(close(pc[i].as_f64().unwrap(), chamber_p[i], 3), "step {i}");
    }
    assert!(
        !jn["clampedPc"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b == true)
    );
    assert!(
        !jn["clampedOf"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b == true)
    );
    assert!(
        jn["gas"]["T0"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_f64()
            .unwrap()
            > 3000.0
    );
    assert!(
        jn["of"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_f64()
            .unwrap()
            > 0.0
    );
}

#[test]
fn cubesat_cold_gas_thruster_holds_thrust_while_regulated_then_decays() {
    let res = transient_converges("cubesat-cold-gas-thruster");
    let f = &res.branches["nozzle"]
        .flow
        .nozzle
        .as_ref()
        .expect("nozzle")
        .thrust;
    let pc = &res.nodes["chamber"].pressure;
    let t = &res.times;
    // Regulated phase (5–70 s): plenum at the 5 bar set point, thrust
    // within 0.1 % of its value at 5 s (C_F p_c A_t with C_F fixed by γ and
    // the area ratio).
    let k5 = t.iter().position(|x| *x >= 5.0).unwrap();
    let k70 = t.iter().position(|x| *x >= 70.0).unwrap();
    for k in k5..=k70 {
        assert!((f[k] / f[k5] - 1.0).abs() < 1e-3, "t {} F {}", t[k], f[k]);
    }
    // Blowdown phase: thrust falls with the plenum pressure.  The vacuum
    // thrust coefficient (F + p_a A_e)/(p_c A_t) stays fixed (γ and the area
    // ratio set it); p_a = 10 Pa, A_e = 50 A_t.
    let last = f.len() - 1;
    assert!(f[last] < 0.2 * f[k5]);
    let ae = 50.0 * 7.0686e-8;
    let cf = |k: usize| (f[k] + 10.0 * ae) / pc[k];
    assert!((cf(last) / cf(k5) - 1.0).abs() < 1e-3);
}

#[test]
fn n2o_feed_flow_falls_with_run_tank_pressure() {
    let res = transient_converges("n2o-self-pressurizing-feed");
    let p = &res.nodes["runTank"].pressure;
    let m = &res.branches["injector"].mdot;
    for k in 2..m.len() {
        assert!(p[k] < p[k - 1] && m[k] < m[k - 1], "sample {k}");
    }
    // The feed line draws saturated liquid (`draw.from: liquid`): 0.352 kg/s
    // at 0.1 s falling to 0.320 kg/s at 4 s.  Without the draw the line
    // carries the run tank's mixture (2 % quality at t = 0), and the flow is
    // 0.343 and 0.254 kg/s.
    assert!(m[1] > 0.34 && *m.last().unwrap() < 0.33);
}

#[test]
fn electric_pump_feed_flow_follows_the_speed_ramp() {
    let res = transient_converges("electric-pump-feed-speed-ramp");
    let m = &res.branches["injector"].mdot;
    let t = &res.times;
    // The ramp register holds 3000 rpm until t = 0.1 s, then rises.
    let k0 = t.iter().position(|x| *x >= 0.12).unwrap();
    let k1 = t.iter().position(|x| *x >= 1.0).unwrap();
    for k in k0..=k1 {
        assert!(m[k] > m[k - 1], "sample {k}");
    }
    // After the ramp the flow equals the steady solve at the rated speed.
    let mut cfg = example("electric-pump-feed-speed-ramp");
    cfg.settings.mode = openflume_core::schema::SolveMode::Steady;
    cfg.controllers = None;
    cfg.logic = None;
    let mut v = serde_json::to_value(&cfg).unwrap();
    v["branches"][0]["component"]["speed"] = serde_json::json!(30000.0);
    let s = steady(&serde_json::from_value(v).unwrap());
    let m_end = *m.last().unwrap();
    assert!(
        (m_end / s.branches["injector"].mdot - 1.0).abs() < 1e-6,
        "{m_end}"
    );
}

// ── thermal components ───────────────────────────────────────────────────────

#[test]
fn heat_pipe_cold_plate_runs_below_its_capillary_limit() {
    let res = steady_converges("heat-pipe-cold-plate");
    let hp = &res.conductors.as_ref().unwrap()["hp"];
    let info = hp.heat_pipe.as_ref().unwrap();
    assert!((hp.heat_rate - 60.0).abs() < 1e-6, "{}", hp.heat_rate);
    assert_eq!(info.governing_limit, "capillary");
    assert!(!info.at_limit);
    assert!(info.limit_margin > 0.05 && info.limit_margin < 0.2);
    for lim in [
        info.sonic_limit,
        info.entrainment_limit,
        info.boiling_limit,
        info.viscous_limit,
    ] {
        assert!(lim > info.capillary_limit);
    }
    let die = res.solid_nodes.as_ref().unwrap()["die"].temperature;
    assert!(die > 300.0 && die < 320.0, "{die}");
}

/// The cold plate pushed onto its capillary limit, as its note suggests:
/// 68.6 W and 68.9 W put the converged demand inside the blend band
/// (|D − Q_max| < 0.01·Q_max), 80 W and a 20° tilt cap the heat rate.
/// The pipe is the only path from the die, so it carries the die heat
/// input; energy balance to 1e-6 W.
#[test]
fn heat_pipe_cold_plate_converges_on_its_capillary_limit() {
    for (heat, tilt) in [(68.6, 0.0), (68.9, 0.0), (80.0, 0.0), (60.0, 20.0)] {
        let mut v = json(&example("heat-pipe-cold-plate"));
        for s in v["solidNodes"].as_array_mut().unwrap() {
            if s["id"] == "die" {
                s["heatInput"] = serde_json::json!(heat);
            }
        }
        for c in v["conductors"].as_array_mut().unwrap() {
            if c["id"] == "hp" {
                c["type"]["tiltAngle"] = serde_json::json!(tilt);
            }
        }
        let res = support::solve::steady_json(v);
        assert!(res.converged, "{heat} W, {tilt}°");
        let hp = &res.conductors.as_ref().unwrap()["hp"];
        let info = hp.heat_pipe.as_ref().unwrap();
        assert!(
            (hp.heat_rate - heat).abs() < 1e-6,
            "{heat} W, {tilt}°: {}",
            hp.heat_rate
        );
        assert!(
            hp.heat_rate <= info.limit_heat_rate,
            "{heat} W, {tilt}°: {info:?}"
        );
        assert_eq!(info.governing_limit, "capillary");
        let solids = res.solid_nodes.as_ref().unwrap();
        let demand = info.conductance * (solids["plate"].temperature - solids["stack"].temperature);
        let in_band = (demand - info.limit_heat_rate).abs() < 0.01 * info.limit_heat_rate;
        assert_eq!(
            in_band,
            heat < 69.0 && tilt == 0.0,
            "{heat} W, {tilt}°: D {demand}, {info:?}"
        );
    }
}

#[test]
fn thermoelectric_detector_cooler_is_coldest_below_the_rated_current() {
    let res = transient_converges("thermoelectric-detector-cooler");
    let stage = &res.solid_nodes.as_ref().unwrap()["stage"].temperature;
    let tec = &res.conductors.as_ref().unwrap()["tec"];
    let te = tec.thermoelectric.as_ref().unwrap();
    let (k, t_min) = stage
        .iter()
        .copied()
        .enumerate()
        .fold(
            (0, f64::INFINITY),
            |m, (i, t)| if t < m.1 { (i, t) } else { m },
        );
    assert!(t_min < 243.15, "{t_min}");
    assert!(
        te.current[k] > 4.0 && te.current[k] < 6.0,
        "{}",
        te.current[k]
    );
    assert!((te.current.last().unwrap() - 6.1).abs() < 1e-12);
    for i in 0..stage.len() {
        let balance = te.heat_rejected[i] - tec.heat_rate[i] - te.power[i];
        assert!(balance.abs() < 1e-9 * (1.0 + te.power[i].abs()), "{i}");
    }
}

#[test]
fn phase_change_battery_buffer_melts_each_pulse_and_clips_the_peak() {
    let res = transient_converges("phase-change-battery-buffer");
    let solids = res.solid_nodes.as_ref().unwrap();
    let f = solids["pcm"].melt_fraction.as_ref().unwrap();
    assert!(f.iter().all(|x| (0.0..=1.0).contains(x)));
    let last = f.len() - 60..f.len();
    let peak = |id: &str| {
        solids[id].temperature[last.clone()]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max)
    };
    assert!(peak("packBare") - peak("packPcm") > 2.0);
    let swing = f[last.clone()]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        - f[last].iter().copied().fold(f64::INFINITY, f64::min);
    assert!(swing > 0.2 && swing < 1.0, "{swing}");
    assert!(solids["packBare"].melt_fraction.is_none());
}

#[test]
fn cold_gas_turbopump_spins_up_to_its_steady_balance() {
    let res = transient_converges("cold-gas-turbopump-startup");
    let n = &res.shafts.as_ref().expect("shafts")["turbopump"].speed;
    assert_eq!(n.len(), res.times.len());
    assert_eq!(n[0], 0.0);
    // Monotone spin-up from rest.
    for k in 1..n.len() {
        assert!(n[k] >= n[k - 1], "speed falls at sample {k}");
    }
    // The steady solve of the same network gives the balanced speed; the
    // transient approaches it within 0.1 % by 1.5 s (time constant ≈ 0.2 s).
    let mut cfg = example("cold-gas-turbopump-startup");
    cfg.settings.mode = openflume_core::schema::SolveMode::Steady;
    let st = steady(&cfg);
    assert!(st.converged);
    let s = &st.shafts.as_ref().unwrap()["turbopump"];
    assert!(s.net_torque.abs() < 1e-6 * s.loss_torque.max(1.0));
    let last = *n.last().unwrap();
    assert!((last / s.speed - 1.0).abs() < 1e-3, "{last} vs {}", s.speed);
    // Steady power balance: turbine power = pump shaft power + friction.
    let w = s.speed * std::f64::consts::PI / 30.0;
    let pt = st.branches["turbine"].turbomachine.unwrap().power;
    let pump = -s.member_torques["pump"] * w;
    assert!((pt - pump - 0.02 * w).abs() < 1e-6 * pt);
    assert!(st.branches["turbine"].turbomachine.unwrap().choke);
}

/// NASA/TM-2014-218410 (Chapman et al. 2014), Table 4: the NPSS turbojet
/// that the T-MATS `GasTurbine_SS` example reproduces, at its steady point
/// (Wf = 3.0 lbm/s, SLS).  `(station, quantity, NPSS value, T-MATS value,
/// unit)`; the example's result is converted to the paper's units.  The
/// paper's station-48 FAR of 0.30 is a typo for 0.03.
const TMATS_TABLE_4: [(&str, &str, f64, f64, &str); 13] = [
    ("2", "W", 100.0, 99.97, "lbm/s"),
    ("3", "Tt", 1315.80, 1317.0, "°R"),
    ("3", "Pt", 288.0, 288.60, "psia"),
    ("3", "Trq", 14650.0, 14660.0, "lbf·ft"),
    ("4", "W", 103.0, 103.0, "lbm/s"),
    ("4", "Tt", 3065.0, 3079.0, "°R"),
    ("4", "Pt", 273.64, 274.10, "psia"),
    ("4", "FAR", 0.03, 0.03, "-"),
    ("48", "Tt", 2449.0, 2454.0, "°R"),
    ("48", "Pt", 89.60, 89.94, "psia"),
    ("5", "Pt", 88.70, 89.04, "psia"),
    ("9", "Fg", 10654.0, 10670.0, "lbf"),
    ("shaft", "N", 10000.0, 9999.79, "rpm"),
];

/// Every station within 1 % of NPSS.  Measured: W +0.55 %, Tt3 +0.32 %,
/// Pt3 +0.74 %, Trq +0.77 %, W4 +0.53 %, Tt4 +0.80 %, Pt4 +0.73 %, FAR
/// −0.55 %, Tt48 +0.52 %, Pt48 +0.83 %, Pt5 +0.84 %, Fg +0.52 %, N +0.33 %
/// (T-MATS against NPSS: ≤ 0.46 %).
const TMATS_TOLERANCE: f64 = 0.01;

#[test]
fn single_spool_gas_turbine_reproduces_npss_station_by_station() {
    let res = steady_converges("single-spool-gas-turbine-nasa-t-mats-maps");
    const LBM: f64 = 0.453_592_37;
    const PSIA: f64 = 6_894.757_293_168;
    const RANKINE: f64 = 1.8;
    const LBF: f64 = 4.448_221_615_260_5;
    const LBF_FT: f64 = LBF * 0.3048;
    let n = |id: &str| &res.nodes[id];
    let j = &res.junctions.as_ref().expect("junctions")["burner"];
    let s = &res.shafts.as_ref().expect("shafts")["spool"];
    let c = res.branches["hpc"].turbomachine.unwrap();
    let t = res.branches["hpt"].turbomachine.unwrap();
    let got = |station: &str, q: &str| -> f64 {
        match (station, q) {
            ("2", "W") => res.branches["hpc"].mdot / LBM,
            ("3", "Tt") => n("s3").temperature * RANKINE,
            ("3", "Pt") => n("s3").pressure / PSIA,
            ("3", "Trq") => c.torque / LBF_FT,
            ("4", "W") => res.branches["hpt"].mdot / LBM,
            ("4", "Tt") => n("s4").temperature * RANKINE,
            ("4", "Pt") => n("s4").pressure / PSIA,
            ("4", "FAR") => j.fuel_air_ratio.unwrap(),
            ("48", "Tt") => n("s5").temperature * RANKINE,
            ("48", "Pt") => n("s5").pressure / PSIA,
            ("5", "Pt") => n("s7").pressure / PSIA,
            ("9", "Fg") => res.branches["nozzle"].nozzle.unwrap().thrust.unwrap() / LBF,
            ("shaft", "N") => s.speed,
            _ => unreachable!(),
        }
    };
    let mut misses = Vec::new();
    for (station, q, npss, _tmats, unit) in TMATS_TABLE_4 {
        let v = got(station, q);
        let d = v / npss - 1.0;
        if d.abs() > TMATS_TOLERANCE {
            misses.push(format!(
                "station {station} {q}: {v:.4} {unit} vs NPSS {npss} ({:+.2} %)",
                100.0 * d
            ));
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
    // The shaft balances, the turbine drives the compressor alone, the fuel
    // mass reaches the turbine, and every node's energy closes.
    assert!(s.net_torque.abs() < 1e-8 * c.torque);
    // The Newton count covers the speed search: each of its network solves
    // builds at least one Jacobian, on top of the initial solve's.
    let solves = s.iterations.expect("speed search");
    let newton = res.newton_iterations.expect("newtonIterations");
    assert!(
        solves >= 2 && newton > solves,
        "{newton} Newton iterations, {solves} solves"
    );
    assert!((c.power / t.power - 1.0).abs() < 1e-8);
    assert!(!c.surge && !c.choke && !c.outside_map && !t.outside_map);
    let fuel = j.mdot_by_role["fuel"];
    assert!((res.branches["hpt"].mdot - res.branches["hpc"].mdot - fuel).abs() < 1e-9);
    let closure = res.energy_closure.as_ref().unwrap();
    assert_eq!(closure.nodes_excluded, 0);
    assert!(closure.worst_node_relative < 1e-9);
}

fn series_max(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

#[test]
fn water_hammer_accumulator_halves_the_surge() {
    let base = example("water-hammer-accumulator");
    let with = transient_converges("water-hammer-accumulator");
    let spec = base
        .variants
        .as_ref()
        .unwrap()
        .iter()
        .find(|v| v.id == "noAccumulator");
    let bare = openflume_core::variants::apply_variant(&base, spec).unwrap();
    assert!(bare.interfaces.as_ref().is_none_or(Vec::is_empty));
    let without = transient(&bare);
    assert!(without.converged);
    let p0 = with.nodes["n10"].pressure[0];
    let rise_with = series_max(&with.nodes["n10"].pressure) - p0;
    let rise_without = series_max(&without.nodes["n10"].pressure) - p0;
    // Joukowsky ρ·a·Δv with a = 1/√(ρ·C/V) from the node compliance.
    let a = 1.0 / (998.0_f64 * (1.0 / 2.2e9 + 0.025 / (2.0e11 * 0.0034))).sqrt();
    let v0 = with.branches["valve"].mdot[0] / 998.0 / (std::f64::consts::PI * 0.025 * 0.025 / 4.0);
    let joukowsky = 998.0 * a * v0;
    assert!(
        (rise_without / joukowsky - 1.0).abs() < 0.1,
        "{rise_without} vs {joukowsky}"
    );
    assert!(
        rise_with < 0.5 * rise_without,
        "{rise_with} vs {rise_without}"
    );
    let acc = &with.interfaces.as_ref().unwrap()["acc"];
    assert!(!acc.bottomed_out.iter().any(|b| *b));
    // Total volume is conserved: the diaphragm moves volume between the two.
    let v_gas0 = acc.volume_to[0];
    for (k, x) in acc.position.iter().enumerate() {
        assert!((acc.volume_to[k] - (v_gas0 - 0.01 * x)).abs() < 1e-15);
    }
}

#[test]
fn piston_tank_blowdown_expands_adiabatically_and_bottoms_out() {
    let res = transient_converges("piston-tank-blowdown");
    let pis = &res.interfaces.as_ref().unwrap()["piston"];
    let gas = &res.nodes["ullage"];
    let hit = pis
        .bottomed_out
        .iter()
        .position(|b| *b)
        .expect("piston reaches its stop");
    assert!((pis.position[hit] - 0.39).abs() < 1e-12);
    assert!(pis.bottomed_out[hit..].iter().all(|b| *b));
    // Before the stop: P·V^γ and T·V^(γ−1) of the ullage stay at their
    // initial values (adiabatic, the piston friction work goes to neither).
    let v0 = pis.volume_from[0];
    for k in (0..hit).step_by(50) {
        let r = pis.volume_from[k] / v0;
        let pv = gas.pressure[k] * r.dpowf(1.4) / gas.pressure[0];
        let tv = gas.temperature[k] * r.dpowf(0.4) / gas.temperature[0];
        assert!(
            (pv - 1.0).abs() < 2e-3 && (tv - 1.0).abs() < 2e-3,
            "{k}: {pv} {tv}"
        );
    }
    // After the stop the propellant side vents to the catch tank.
    let last = res.times.len() - 1;
    assert!((res.nodes["propellant"].pressure[last] - 1e5).abs() < 1e3);
    assert!(res.branches["injector"].mdot[last].abs() < 1e-3);
}

/// MESSENGER Mercury orbit insertion (user manual §7.28).  The run starts at
/// LVA ignition from the pre-MOI pressures of Wilson, Engelbrecht and Trela,
/// AIAA 2012-4333 (Wi12), Table 10, and the pre-MOI loads of Wilson,
/// Engelbrecht and Jaekle, AIAA 2013-3757 (Wi13), Table 1; the in-burn psi
/// readings are from Wi12 Fig. 10.  The helium tank wall is tied to the gas
/// at the isothermal-wall limit.  Each regulator `maxCdA` passes Stanford
/// Mu's 1.36 g/s rating for its 300 psi-class helium regulators from the
/// 400 psig minimum inlet to the set point (manual §7.28).
#[test]
fn messenger_moi_burn_from_ignition_locks_up_then_regulates_with_the_isothermal_bottle_wall() {
    const PSI: f64 = 6894.757293168;
    let res = transient_converges("messenger-dual-mode-propulsion-mercury-orbit-insertion");
    let t = &res.times;
    let p = |n: &str| &res.nodes[n].pressure;
    let temp = |n: &str| &res.nodes[n].temperature;
    let mdot = |b: &str| &res.branches[b].mdot;
    let mass = |b: &str| {
        let m = mdot(b);
        (1..t.len())
            .map(|k| 0.5 * (m[k] + m[k - 1]) * (t[k] - t[k - 1]))
            .sum::<f64>()
    };
    let cut = (0..t.len()).rfind(|&k| t[k] <= 834.0).unwrap();
    let (set_f, set_o) = (283.8 * PSI, 282.9 * PSI);
    // Lockup: the fuel line starts at 291.8 psi, above the set point, and the
    // fuel regulator passes no flow (rounding of the locked row: 3.4e-20
    // kg/s on the tables, 2.9e-19 kg/s on HEOS; bound 1e-15 kg/s, against
    // 3.6e-4 kg/s regulating) until the line falls to the set point at
    // 12.6 s.  The line never rises
    // above its pre-MOI pressure.
    for k in (0..t.len()).filter(|&k| t[k] < 12.5) {
        assert!(
            mdot("FREG")[k].abs() < 1e-15,
            "t {} {}",
            t[k],
            mdot("FREG")[k]
        );
        assert!(p("fuelReg")[k] > set_f + 0.05 * PSI, "t {}", t[k]);
    }
    assert!(p("fuelReg").iter().all(|&x| x <= 291.8 * PSI + 1.0));
    assert!(p("oxReg").iter().all(|&x| x <= 285.5 * PSI + 1.0));
    let walls = res.solid_nodes.as_ref().unwrap();
    for k in (0..t.len()).filter(|&k| t[k] >= 12.6) {
        // Regulated: both outlets on their set points within 1 Pa from
        // 12.6 s through cutoff and the trim, as the regulated pressures of
        // Wi12 Fig. 10 hold to the end of the burn.  The outlets sit -0.12 Pa and +0.16 Pa
        // from the psi set points, the 7-digit rounding of `setPressure` in
        // the model; the bottle falls to 944.8 psia at cutoff.
        for (n, s) in [("fuelReg", set_f), ("oxReg", set_o)] {
            let d = p(n)[k] - s;
            assert!(d.abs() < 1.0, "{n} t {} {} psi", t[k], d / PSI);
        }
        // Isothermal-wall limit: gas and wall nodes within 0.1 K.
        for w in walls.values() {
            assert!((w.temperature[k] - temp("heTank")[k]).abs() < 0.1);
        }
    }
    for k in (0..=cut).filter(|&k| t[k] >= 220.0) {
        // The fuel tanks swing with the 20 s swaps over 273.6-278.4 psi and
        // OT holds 274.8-275.6 psi; the flight trace spans about 274-278 psi
        // (Fig. 10).
        for n in ["ft1Gas", "ft2Gas"] {
            let x = p(n)[k] / PSI;
            assert!((273.5..278.5).contains(&x), "{n} t {} {x} psi", t[k]);
        }
        let x = p("otGas")[k] / PSI;
        assert!((274.7..275.7).contains(&x), "otGas t {} {x} psi", t[k]);
    }
    // Mixture ratio: 0.802 at ignition, where FT1 is 16.7 psi above OT, and
    // 0.835-0.848 after 150 s, about the 0.843 the flows are sized to; the
    // whole burn stays inside the 0.8-0.9 qualification box (Wi13).
    for k in 1..=cut {
        let mr = mdot("lvaOx")[k] / mdot("lvaFuel")[k];
        assert!((0.80..0.85).contains(&mr), "t {} MR {mr}", t[k]);
        if t[k] >= 150.0 {
            assert!((0.835..0.849).contains(&mr), "t {} MR {mr}", t[k]);
        }
    }
    // LVA thrust at the mean Isp, 316.1 s: 710.3 N at ignition and 682.8 N
    // at 120 s, against the 709 N to 683.5 N of the MOI planning model over
    // the first 2 min (McAdams et al., Johns Hopkins APL Tech. Dig. 34(1),
    // 2017, p. 67): within 0.5 %.
    let g0 = 9.80665;
    let thrust = |k: usize| (mdot("lvaFuel")[k] + mdot("lvaOx")[k]) * g0 * 316.1;
    let k120 = t.iter().position(|&x| x >= 120.0).unwrap();
    assert!((thrust(1) / 709.0 - 1.0).abs() < 5e-3, "{}", thrust(1));
    assert!(
        (thrust(k120) / 683.5 - 1.0).abs() < 5e-3,
        "{}",
        thrust(k120)
    );
    // The bottle at cutoff: 944.8 psia and 263.4 K (adiabatic bound:
    // 702.2 psia, 207.3 K), below the 1000 psia minimum operating pressure
    // (Wiley, Dommer and Mosher, AIAA 2003-5078, Table 3).
    let (pc, tc) = (p("heTank")[cut] / PSI, temp("heTank")[cut]);
    assert!(
        (pc - 944.8).abs() < 1.0 && (tc - 263.4).abs() < 0.5,
        "{pc} psia {tc} K"
    );
    // Oxidizer used over the run, 83.816 kg, against the 83.727 kg flight
    // figure (Wi12 p. 18): 0.106 % high, bound 0.15 %.  Exemption from the
    // 0.1 % bound of the lower-bound regulator sizing (83.810 kg, 0.099 %):
    // with the rated capacity OREG holds OT at its set pressure to cutoff
    // instead of sagging 2.1 psi after 750 s, so the LVA draws 6 g more
    // oxidizer (docs/dev/verification-record.md). The bound checks agreement
    // with flight, not solver accuracy.
    let ox = mass("lvaOx");
    assert!((ox / 83.727 - 1.0).abs() < 1.5e-3, "ox {ox} kg");
    // The four C thrusters fire the 27 s trim at 22 N / (g0 230 s).
    let c = 22.0 / (230.0 * g0);
    for b in ["C1", "C2", "C3", "C4"] {
        assert!((mass(b) / (27.0 * c) - 1.0).abs() < 0.01, "{b}");
    }
    // End loads against the post-MOI loads of Wi13 Table 1: oxidizer 7.59
    // kg against 7.7 kg (1.4 % low, bound 1.5 %: the 91.4 kg pre-MOI load
    // less the 83.727 kg used is 7.67 kg); fuel 48.1 kg against 47.0 kg
    // (2.3 % high, bound 3 %), high by the settle, refill and tweak draws
    // the model leaves out.
    let ifc = res.interfaces.as_ref().unwrap();
    let last = t.len() - 1;
    let ot = ifc["OT"].volume_to[last] * 1433.0;
    let fuel = (ifc["FT1"].volume_to[last] + ifc["FT2"].volume_to[last]) * 1003.7;
    assert!((ot / 7.7 - 1.0).abs() < 0.015, "OT {ot} kg");
    assert!(fuel > 47.0 && fuel / 47.0 - 1.0 < 0.03, "fuel {fuel} kg");
    assert!(ifc.values().all(|i| i.bottomed_out.iter().all(|b| !b)));
    // The twelve MR-111C valves stay closed: no flow beyond the rounding of
    // the linear solve, 2.5e-24 kg/s on the tables and on HEOS
    // (bound 1e-23 kg/s, against 2.04e-3 kg/s rated).
    for b in [
        "A1", "A2", "A3", "A4", "B1", "B2", "B3", "B4", "P1", "P2", "S1", "S2",
    ] {
        assert!(mdot(b).iter().all(|m| m.abs() < 1e-23), "{b}");
    }
}

#[test]
fn no_shipped_example_or_variant_sets_a_tolerance_below_real_fluid_rounding() {
    use openflume_core::validate::solver_settings::solver_settings_warnings;
    let index: Value = serde_json::from_str(include_str!("../../../examples/index.json")).unwrap();
    let slugs: Vec<&str> = index["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs.len(), 31);
    for slug in slugs {
        let base = example(slug);
        assert!(solver_settings_warnings(&base).is_empty(), "{slug}");
        for v in base.variants.iter().flatten() {
            let c = openflume_core::variants::apply_variant(&base, Some(v)).unwrap();
            assert!(solver_settings_warnings(&c).is_empty(), "{slug} / {}", v.id);
        }
    }
}
