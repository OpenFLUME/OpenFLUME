//! Pump shaft power in the fluid energy balance.
//!
//! The shaft power of a pump at forward flow is W = Q ΔP_rise/η with
//! Q = ṁ/ρ at the inlet node (user manual §4.3, pump).  Where the fluid's
//! enthalpy carries the flow work (real fluid, INCOMP, gases) the outlet
//! takes all of it, h_out − h_in = W/ṁ; on the caloric liquids
//! (h = cp T) only the dissipated share W(1 − η) heats the fluid.  The
//! references are computed here from `openflume_heos` directly and from
//! closed forms, never from solver output properties.

mod support;

use openflume_core::schema::{SteadyResult, TransientResult};
use openflume_heos::{HeosState, InputPair};
use serde_json::{Value, json};
use support::models::{example, json as to_json};
use support::solve::{cfg, last, steady, steady_json, transient_json};

const P_IN: f64 = 1.0e6;
const T_IN: f64 = 300.0;

/// Boundary at (1 MPa, 300 K) → pump (≈ 10 MPa rise) → internal node →
/// orifice → boundary at 1 MPa.  `fluid` is the network fluid,
/// `efficiency` the pump's (absent when `None`).
fn pump_line(fluid: Value, efficiency: Option<f64>, mode: &str) -> Value {
    let mut pump = json!({
        "type": "pump",
        "curve": [[0.0, 1.05e7], [0.01, 0.95e7]]
    });
    if let Some(eta) = efficiency {
        pump["efficiency"] = json!(eta);
    }
    json!({
        "settings": { "mode": mode, "dt": 0.01, "endTime": 0.5, "tolerance": 1e-9,
                      "maxIterations": 200, "relaxation": 0.9 },
        "fluid": fluid,
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": P_IN, "temperature": T_IN },
            { "id": "out", "type": "internal", "pressure": 1.1e7, "temperature": T_IN,
              "volume": 1e-5 },
            { "id": "sink", "type": "boundary", "pressure": P_IN, "temperature": T_IN }
        ],
        "branches": [
            { "id": "pump", "from": "in", "to": "out", "component": pump },
            { "id": "inj", "from": "out", "to": "sink",
              "component": { "type": "orifice", "area": 1.5e-5, "cd": 0.65 } }
        ]
    })
}

fn water_heos() -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": "Water", "backend": "heos" } })
}

fn heos_water(pair: InputPair, a: f64, b: f64) -> HeosState {
    let mut s = HeosState::by_name("Water").unwrap();
    s.update(pair, a, b).unwrap();
    s
}

/// Inlet state from HEOS: (ρ, h, s, c).
fn inlet() -> (f64, f64, f64, f64) {
    let mut s = heos_water(InputPair::PT, P_IN, T_IN);
    (
        s.rhomass(),
        s.hmass().unwrap(),
        s.smass().unwrap(),
        s.speed_sound().unwrap(),
    )
}

fn steady_h(r: &SteadyResult, id: &str) -> f64 {
    r.nodes[id]
        .properties
        .enthalpy
        .expect("real-fluid enthalpy")
}

fn final_h(r: &TransientResult, id: &str) -> f64 {
    last(
        r.nodes[id]
            .properties
            .enthalpy
            .as_ref()
            .expect("real-fluid enthalpy"),
    )
}

/// Real fluid, η = 1, steady (segregated enthalpy update) and transient
/// (enthalpy in the Newton unknowns).
///
/// * The outlet takes the shaft power: Δh = ΔP/ρ_in with ρ_in from HEOS at
///   the inlet boundary.  Tolerance 1e-7 of Δh (≈ 1 mJ/kg): the energy
///   rows and the steady enthalpy sweep converge far below it at a 1e-9
///   solver tolerance.
/// * Against the isentrope h(P_out, s_in) − h_in from HEOS: ΔP/ρ_in is
///   ∫v dP at the inlet volume, so it exceeds the isentropic Δh_s by the
///   compressibility term ≈ Δh_s ΔP/(2ρc²) (v falls by ΔP/(ρc²) along the
///   isentrope), 0.23 % for water at 10 MPa.  Asserted: the excess lies
///   within 5 % of that leading term (measured 0.991×; the remainder is
///   of higher order in ΔP/(ρc²)).
#[test]
fn real_fluid_pump_raises_enthalpy_by_the_isentropic_work() {
    let (rho, h_in, s_in, c) = inlet();
    let st = steady_json(pump_line(water_heos(), None, "steady"));
    assert!(st.converged);
    let tr = transient_json(pump_line(water_heos(), None, "transient"));
    assert!(tr.converged);
    for (label, p_out, h_out) in [
        ("steady", st.nodes["out"].pressure, steady_h(&st, "out")),
        (
            "transient",
            last(&tr.nodes["out"].pressure),
            final_h(&tr, "out"),
        ),
    ] {
        let dp = p_out - P_IN;
        assert!((9.0e6..1.1e7).contains(&dp), "{label}: ΔP {dp}");
        let dh = h_out - h_in;
        let dh_work = dp / rho;
        assert!(
            (dh / dh_work - 1.0).abs() < 1e-7,
            "{label}: Δh {dh} vs ΔP/ρ {dh_work}"
        );
        let mut out_s = heos_water(InputPair::PSmass, p_out, s_in);
        let dh_s = out_s.hmass().unwrap() - h_in;
        let lead = dh_s * dp / (2.0 * rho * c * c);
        let excess = dh - dh_s;
        assert!(
            (excess / lead - 1.0).abs() < 0.05,
            "{label}: Δh − Δh_s = {excess} J/kg, leading term {lead} J/kg"
        );
    }
    // The isenthalpic outlet of a pump without work would sit at h_in, and
    // a compressed liquid at h_in is colder than the inlet; with the work
    // the outlet is warmer.
    assert!(st.nodes["out"].temperature > T_IN);
}

/// Real fluid, η = 0.7: the outlet carries the full shaft power W = ṁΔP/(ρη),
/// so its enthalpy exceeds the ideal pump's ΔP/ρ by the dissipation
/// W(1 − η)/ṁ = ΔP/ρ (1/η − 1).  The pressure rise does not depend on η.
/// Tolerance 1e-7 of the dissipated enthalpy, as above.
#[test]
fn real_fluid_pump_below_unit_efficiency_adds_the_dissipation() {
    let (rho, h_in, _, _) = inlet();
    let eta = 0.7;
    let r = steady_json(pump_line(water_heos(), Some(eta), "steady"));
    assert!(r.converged);
    let dp = r.nodes["out"].pressure - P_IN;
    let dh = steady_h(&r, "out") - h_in;
    let dissipated = dp / rho * (1.0 / eta - 1.0);
    let excess = dh - dp / rho;
    assert!(
        (excess / dissipated - 1.0).abs() < 1e-7,
        "excess {excess} vs W(1−η)/ṁ {dissipated}"
    );
}

/// The steady energy closure counts the pump work: on the pumped real-fluid
/// line the outlet node's balance ṁ(h_in − h_out) + W closes to 1e-9 of W
/// (without the work term it would be open by W, ≈ 14 kW).
#[test]
fn energy_closure_counts_pump_work() {
    let (rho, _, _, _) = inlet();
    let r = steady_json(pump_line(water_heos(), None, "steady"));
    let c = r.energy_closure.as_ref().expect("steady energy closure");
    let mdot = r.branches["pump"].mdot;
    let w = mdot / rho * (r.nodes["out"].pressure - P_IN);
    assert!(w > 1e4, "W {w}");
    assert!(c.global_w.abs() < 1e-9 * w, "{c:?}");
    assert!(c.worst_node_w.abs() < 1e-9 * w, "{c:?}");
    // The throughput scale holds |W| and ṁ|Δh| = W.
    assert!((c.scale_w / (2.0 * w) - 1.0).abs() < 1e-6, "{c:?}");
    assert!(r.warnings.is_none(), "{:?}", r.warnings);
}

fn water_incompressible() -> Value {
    json!({ "model": "incompressible", "params": { "rho": 998.0, "mu": 1e-3, "cp": 4182.0 } })
}

/// Incompressible liquid (h = cp T carries no flow work), η = 0.7: only the
/// dissipation heats the fluid, ΔT = ΔP (1/η − 1)/(ρ cp) (closed form), to
/// 1e-6 relative, steady and transient (temperature-state energy update).
#[test]
fn caloric_liquid_takes_only_the_dissipated_pump_work() {
    let eta = 0.7;
    let st = steady_json(pump_line(water_incompressible(), Some(eta), "steady"));
    assert!(st.converged);
    let tr = transient_json(pump_line(water_incompressible(), Some(eta), "transient"));
    assert!(tr.converged);
    for (label, p_out, t_out) in [
        (
            "steady",
            st.nodes["out"].pressure,
            st.nodes["out"].temperature,
        ),
        (
            "transient",
            last(&tr.nodes["out"].pressure),
            last(&tr.nodes["out"].temperature),
        ),
    ] {
        let dt_ref = (p_out - P_IN) * (1.0 / eta - 1.0) / (998.0 * 4182.0);
        assert!(dt_ref > 1.0, "{label}: {dt_ref}");
        let dt = t_out - T_IN;
        assert!(
            (dt / dt_ref - 1.0).abs() < 1e-6,
            "{label}: ΔT {dt} vs {dt_ref}"
        );
    }
}

/// Incompressible liquid with no efficiency, or η = 1: the pump does no
/// dissipation and the fluid is not in the pump list, so the outlet keeps
/// the inlet temperature bit for bit, steady and transient.
#[test]
fn caloric_liquid_at_unit_efficiency_is_isothermal() {
    for eta in [None, Some(1.0)] {
        let st = steady_json(pump_line(water_incompressible(), eta, "steady"));
        assert_eq!(st.nodes["out"].temperature, T_IN, "{eta:?}");
        let tr = transient_json(pump_line(water_incompressible(), eta, "transient"));
        assert!(
            tr.nodes["out"].temperature.iter().all(|&t| t == T_IN),
            "{eta:?}"
        );
    }
}

/// A turbine driving a pump on one shaft (the shipped cold-gas turbopump),
/// steady.  The shaft balance gives turbine power = pump shaft power +
/// friction τ_f ω, to its stopping bound: net torque 1e-8 of the sum of
/// the torque magnitudes (`SHAFT_TORQUE_REL_TOL`), so 1e-8 of
/// P_t + P_p + P_f in power.  The
/// water takes the pump's shaft power W_p = −τ_p ω: on the caloric water of
/// the example its dissipated share ṁ cp ΔT = W_p (1 − η), on real-fluid
/// water (HEOS) all of it, ṁ Δh = W_p.  Both to 1e-6 of W_p: the solver
/// tolerance is 1e-6 and the torque is evaluated at the solver's state.
#[test]
fn turbopump_shaft_carries_turbine_power_into_the_pumped_liquid() {
    let base = to_json(&example("cold-gas-turbopump-startup"));
    let mut real = base.clone();
    real["fluids"]["water"] = water_heos();
    for (label, v, flow_work) in [("incompressible", base, false), ("realFluid", real, true)] {
        let r = steady(&cfg(v));
        assert!(r.converged, "{label}");
        let shaft = &r.shafts.as_ref().unwrap()["turbopump"];
        let omega = shaft.speed * std::f64::consts::PI / 30.0;
        let p_turbine = r.branches["turbine"].turbomachine.unwrap().power;
        let p_pump = -shaft.member_torques["pump"] * omega;
        let p_friction = shaft.loss_torque * omega;
        assert!(p_pump > 5e3, "{label}: {p_pump}");
        assert!(
            (p_turbine - p_pump - p_friction).abs() < 1e-8 * (p_turbine + p_pump + p_friction),
            "{label}: turbine {p_turbine} W, pump {p_pump} W, friction {p_friction} W"
        );
        let mdot = r.branches["pump"].mdot;
        let into_water = if flow_work {
            let h_tank = heos_water(InputPair::PT, 3e5, 293.0).hmass().unwrap();
            mdot * (steady_h(&r, "pumpOut") - h_tank)
        } else {
            mdot * 4180.0 * (r.nodes["pumpOut"].temperature - 293.0) / (1.0 - 0.5)
        };
        assert!(
            (into_water / p_pump - 1.0).abs() < 1e-6,
            "{label}: water takes {into_water} W of {p_pump} W"
        );
    }
}

/// Boundary A → orifice → n1 → pump on a shaft (η = 0.5) → n2 → orifice →
/// boundary B, steady, the shaft held by a motor torque `tau_m` (negative:
/// a generator load).  `initial` seeds the branch flows.
fn shaft_pump_line(fluid: Value, p_a: f64, p_b: f64, tau_m: f64, initial: f64) -> Value {
    let int = |id: &str, p: f64| json!({ "id": id, "type": "internal", "pressure": p, "temperature": 293.0, "volume": 1e-4 });
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": fluid,
        "shafts": [{ "id": "s", "members": [{ "branch": "pump" }], "speed": 30000,
                     "motorTorque": tau_m }],
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": p_a, "temperature": 293.0 },
            int("n1", p_a), int("n2", p_b),
            { "id": "B", "type": "boundary", "pressure": p_b, "temperature": 293.0 }
        ],
        "branches": [
            { "id": "inlet", "from": "A", "to": "n1", "initialMdot": initial,
              "component": { "type": "orifice", "area": 1e-4, "cd": 0.65 } },
            { "id": "pump", "from": "n1", "to": "n2", "initialMdot": initial,
              "component": { "type": "pump",
                "curve": [[0.0, 4.0e6], [0.0005, 3.6e6], [0.001, 2.6e6], [0.0015, 0.0]],
                "ratedSpeed": 30000, "speed": 30000, "efficiency": 0.5,
                "lockedRotorK": 10, "lockedRotorArea": 0.000113097 } },
            { "id": "outlet", "from": "n2", "to": "B", "initialMdot": initial,
              "component": { "type": "orifice", "area": 2e-5, "cd": 0.65 } }
        ]
    })
}

/// Shaft and fluid close on a shaft pump in its three operating regions,
/// steady, on real-fluid (HEOS) and caloric water:
///
/// * forward flow, positive rise (a pump), held by a 1 N·m motor;
/// * reverse flow against the rise (60 bar back-pressure);
/// * forward flow beyond free delivery, negative rise.
///
/// The last two are the dissipation and braking regions of a forward-turning
/// pump, where the single-quadrant model takes no shaft power; their shaft
/// has no motor and is balanced at its initial speed.  With H = Q (P_n2 −
/// P_n1) the hydraulic power from the solved state (Q = ṁ/ρ of the node the
/// flow leaves), the pump absorbs P_shaft = −τ_pump ω, which must be H/η for
/// H ≥ 0 (to 1e-6 relative: the momentum rows converge the rise to the
/// solver tolerance) and exactly 0 for H < 0.  The shaft balance
/// τ_m + τ_pump = 0 holds to its 1e-8 bound.  The fluid takes P_shaft (real
/// fluid: ṁ Δh across the pump, discharge side minus the side the flow
/// leaves, so h is unchanged for H < 0) or the dissipation P_shaft − H
/// (caloric: ṁ cp ΔT; H(1/η − 1) or |H|, never negative), both to 1e-6 of
/// |H|, and the steady energy closure holds.
#[test]
fn shaft_pump_closes_shaft_and_fluid_work_in_every_quadrant() {
    let eta = 0.5;
    // (label, P_A, P_B, motor torque, seed ṁ, expected sign of ṁ and of H)
    let cases = [
        ("forward", 3e5, 3e5, 1.0, 0.5, 1.0, 1.0),
        ("reverse", 3e5, 6e6, 0.0, -0.5, -1.0, -1.0),
        ("beyond free delivery", 1e7, 3e5, 0.0, 2.0, 1.0, -1.0),
    ];
    for (flow_work, fluid) in [(true, water_heos()), (false, water_incompressible())] {
        for (label, p_a, p_b, tau_m, seed, s_m, s_h) in cases {
            let r = steady_json(shaft_pump_line(fluid.clone(), p_a, p_b, tau_m, seed));
            let tag = format!("{label} (flow work {flow_work})");
            assert!(r.converged, "{tag}: {:?}", r.warnings);
            let mdot = r.branches["pump"].mdot;
            let (n1, n2) = (&r.nodes["n1"], &r.nodes["n2"]);
            let (leave, down) = if mdot >= 0.0 { (n1, n2) } else { (n2, n1) };
            let rho = if flow_work {
                heos_water(InputPair::PT, leave.pressure, leave.temperature).rhomass()
            } else {
                998.0
            };
            let h = mdot / rho * (n2.pressure - n1.pressure);
            assert!(mdot * s_m > 0.0 && h * s_h > 0.0, "{tag}: ṁ {mdot}, H {h}");
            let shaft = &r.shafts.as_ref().unwrap()["s"];
            let omega = shaft.speed * std::f64::consts::PI / 30.0;
            let p_shaft = -shaft.member_torques["pump"] * omega;
            if h >= 0.0 {
                assert!(
                    (p_shaft / (h / eta) - 1.0).abs() < 1e-6,
                    "{tag}: P_shaft {p_shaft} W vs H/η {} W",
                    h / eta
                );
            } else {
                assert_eq!(p_shaft, 0.0, "{tag}: H {h} W");
                assert_eq!(shaft.speed, 30000.0, "{tag}");
            }
            assert!(
                (tau_m + shaft.member_torques["pump"]).abs() <= 1e-8 * 2.0 * tau_m.abs(),
                "{tag}: {shaft:?}"
            );
            let into_fluid = if flow_work {
                mdot.abs()
                    * (down.properties.enthalpy.unwrap() - leave.properties.enthalpy.unwrap())
            } else {
                mdot.abs() * 4182.0 * (down.temperature - leave.temperature)
            };
            let reference = if flow_work { p_shaft } else { p_shaft - h };
            assert!(
                (into_fluid - reference).abs() < 1e-6 * h.abs(),
                "{tag}: fluid takes {into_fluid} W, reference {reference} W (H {h} W)"
            );
            if !flow_work {
                assert!(reference > 0.0, "{tag}: dissipation {reference}");
            }
            let c = r.energy_closure.as_ref().unwrap();
            assert!(
                c.global_relative <= c.bound && c.worst_node_relative <= c.bound,
                "{tag}: {c:?}"
            );
        }
    }
}

/// The audit repro of reverse flow on a shaft: a shaft at 30 000 rpm whose
/// pump (η = 0.5, 4 MPa shut-off) faces 60 bar back-pressure, transient.
/// The flow reverses at once.  The pump takes no torque while H = Q·rise <
/// 0, so an unpowered, frictionless shaft keeps its speed: every sample is
/// at most 30 000 rpm, with no tolerance (the update is ω + Δt·0/I, exact),
/// and the pump's torque on the shaft is never positive.  With 0.02 N·m of
/// bearing friction the speed never rises.  Measured before: the shaft
/// gained 5812 rpm in 0.5 s on |H|/η (4678 W from 2327 W of hydraulic
/// power), and 4861 rpm on η|H|.
#[test]
fn reverse_flow_does_not_drive_an_unpowered_shaft() {
    for friction in [0.0, 0.02] {
        let r = transient_json(json!({
            "settings": { "mode": "transient", "dt": 0.002, "endTime": 0.5, "tolerance": 1e-6,
                          "maxIterations": 200, "relaxation": 0.9 },
            "fluid": water_incompressible(),
            "shafts": [{ "id": "s", "members": [{ "branch": "pump" }], "speed": 30000,
                         "inertia": 0.0003, "frictionTorque": friction }],
            "nodes": [
                { "id": "tank", "type": "boundary", "pressure": 3e5, "temperature": 293.0 },
                { "id": "pumpOut", "type": "internal", "pressure": 3e5, "temperature": 293.0,
                  "volume": 1e-4 },
                { "id": "hp", "type": "boundary", "pressure": 6e6, "temperature": 293.0 }
            ],
            "branches": [
                { "id": "pump", "from": "tank", "to": "pumpOut", "initialMdot": 0.3,
                  "component": { "type": "pump",
                    "curve": [[0.0, 4.0e6], [0.0005, 3.6e6], [0.001, 2.6e6], [0.0015, 0.0]],
                    "ratedSpeed": 30000, "speed": 30000, "efficiency": 0.5,
                    "lockedRotorK": 10, "lockedRotorArea": 0.000113097 } },
                { "id": "line", "from": "pumpOut", "to": "hp", "initialMdot": 0.3,
                  "component": { "type": "orifice", "area": 2e-5, "cd": 0.65 } }
            ]
        }));
        assert!(r.converged);
        let hist = &r.shafts.as_ref().unwrap()["s"];
        let b = &r.branches["pump"];
        assert!(b.mdot[1..].iter().all(|&m| m < 0.0), "the flow reverses");
        assert!(
            hist.member_torques["pump"].iter().all(|&t| t <= 0.0),
            "friction {friction}: the pump never drives the shaft"
        );
        for w in hist.speed.windows(2) {
            assert!(
                w[1] <= w[0],
                "friction {friction}: speed rises {} → {}",
                w[0],
                w[1]
            );
        }
        assert!(hist.speed.iter().all(|&n| n <= 30000.0));
        if friction == 0.0 {
            assert_eq!(last(&hist.speed), 30000.0);
        } else {
            assert!(last(&hist.speed) < 30000.0);
        }
    }
}
