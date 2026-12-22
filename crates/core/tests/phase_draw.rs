//! Phase-selective outflow (`Branch::draw`) from lumped two-phase nodes.
//!
//! Reference: the equilibrium tank of Zimmerman, Waxman, Cantwell & Zilliac,
//! "Review and Evaluation of Models for Self-Pressurizing Propellant Tank
//! Dynamics", AIAA 2013-4045, doi:10.2514/6.2013-4045: liquid and vapor at one saturation
//! temperature in a rigid tank, liquid leaving at h_f(P).  With the tank mass
//! m and the volume V fixed, the quality follows from m, and
//!
//! ```text
//!   U(m, P) = m u_f + (V − m v_f) (u_g − u_f)/(v_g − v_f)
//!   dm/dt = −ṁ,   dU/dt = −ṁ h_d + Q
//!   dP/dt = (dU/dt − ∂U/∂m · dm/dt) / ∂U/∂P
//! ```
//!
//! with h_d = h_f (liquid draw) or h_g (vapor draw).  The tests integrate
//! that ODE by RK4 on HEOS saturation properties alone, independent of the
//! solver's (P, h) machinery, and compare the solver's backward-Euler steps
//! with it.

mod support;

use openflume_core::fluids::{FluidModel, RealFluid};
use openflume_core::schema::TransientResult;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::models::example;
use support::solve::{cfg, steady_json, transient_json};

const V_TANK: f64 = 0.005; // m³

fn n2o() -> RealFluid {
    RealFluid::new("NitrousOxide").unwrap()
}

fn settings(dt: f64, end: f64) -> Value {
    json!({ "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-9,
            "maxIterations": 200, "timeStepping": "fixed" })
}

fn heos_n2o() -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": "NitrousOxide", "backend": "heos" } })
}

/// A rigid 5 L N₂O tank at 48 bar drained (or vented) by a flow source of
/// `mdot` \[kg/s\] into a 20 bar boundary, with `heat` \[W\] into the tank.
fn tank(dt: f64, end: f64, quality: f64, mdot: f64, heat: f64, draw: Option<&str>) -> Value {
    let mut src = json!({ "id": "out", "from": "tank", "to": "sink", "initialMdot": mdot,
        "component": { "type": "flowSource", "massFlow": mdot } });
    if let Some(phase) = draw {
        src["draw"] = json!({ "from": phase });
    }
    json!({
        "settings": settings(dt, end),
        "fluid": heos_n2o(),
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 4.8e6, "quality": quality,
              "volume": V_TANK, "heatInput": heat },
            { "id": "sink", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 }
        ],
        "branches": [src]
    })
}

/// U(m, P) \[J\] of the saturated tank, its partials and h_f, h_g \[J/kg\].
struct Sat {
    du_dm: f64,
    du_dp: f64,
    hf: f64,
    hg: f64,
}

fn sat(f: &RealFluid, m: f64, p: f64) -> Sat {
    let parts = |p: f64| {
        let s = f.saturation(p).unwrap();
        let (vf, vg) = (1.0 / s.rhof, 1.0 / s.rhog);
        (s.uf, vf, (s.ug - s.uf) / (vg - vf))
    };
    let (uf, vf, r) = parts(p);
    // Central differences of the saturation curve over ±1e-6·P: truncation
    // O(1e-12) and round-off O(1e-10) relative, far below the step errors
    // compared here.
    let dp = 1e-6 * p;
    let (uf1, vf1, r1) = parts(p + dp);
    let (uf0, vf0, r0) = parts(p - dp);
    let s = f.saturation(p).unwrap();
    Sat {
        du_dm: uf - vf * r,
        du_dp: m * (uf1 - uf0) / (2.0 * dp) + (V_TANK - m * vf) * (r1 - r0) / (2.0 * dp)
            - m * (vf1 - vf0) / (2.0 * dp) * r,
        hf: s.hf,
        hg: s.hg,
    }
}

/// RK4 (4000 steps) of the equilibrium tank from (m0, P0) to `end` \[s\]:
/// P(end) \[Pa\].
fn equilibrium_tank(m0: f64, p0: f64, mdot: f64, heat: f64, vapor: bool, end: f64) -> f64 {
    let f = n2o();
    let rate = |m: f64, p: f64| {
        let s = sat(&f, m, p);
        let hd = if vapor { s.hg } else { s.hf };
        (-mdot * hd + heat + mdot * s.du_dm) / s.du_dp
    };
    let n = 4000;
    let h = end / f64::from(n);
    let (mut m, mut p) = (m0, p0);
    for _ in 0..n {
        let k1 = rate(m, p);
        let k2 = rate(m - 0.5 * h * mdot, p + 0.5 * h * k1);
        let k3 = rate(m - 0.5 * h * mdot, p + 0.5 * h * k2);
        let k4 = rate(m - h * mdot, p + h * k3);
        p += h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
        m -= h * mdot;
    }
    p
}

/// Per step, |Δ(m u)/dt − (−ṁ h_d + Q)| over the step's latent throughput
/// ṁ·h_fg, with h_d the saturated phase at the step's end pressure: the
/// tank's backward-Euler energy balance with the drawn enthalpy.
fn worst_energy_closure(r: &TransientResult, dt: f64, mdot: f64, heat: f64, vapor: bool) -> f64 {
    let f = n2o();
    let t = &r.nodes["tank"];
    let u = t.properties.internal_energy.as_ref().unwrap();
    let mut worst: f64 = 0.0;
    for k in 1..t.pressure.len() {
        let s = f.saturation(t.pressure[k]).unwrap();
        let hd = if vapor { s.hg } else { s.hf };
        let storage = (t.density[k] * u[k] - t.density[k - 1] * u[k - 1]) * V_TANK / dt;
        worst = worst.max(((storage - (-mdot * hd + heat)) / (mdot * (s.hg - s.hf))).abs());
    }
    worst
}

/// P(2 s) of the solver against the equilibrium tank at dt = 0.1, 0.05 and
/// 0.025 s: the relative errors, and that of the Richardson extrapolation
/// 2·P(dt/2) − P(dt) of the two finest.
fn convergence(quality: f64, mdot: f64, heat: f64, phase: &str) -> (Vec<f64>, f64) {
    let vapor = phase == "vapor";
    let mut errors = Vec::new();
    let mut ends = Vec::new();
    let mut p_ref = 0.0;
    for dt in [0.1, 0.05, 0.025] {
        let r = transient_json(tank(dt, 2.0, quality, mdot, heat, Some(phase)));
        assert!(r.converged, "{phase} dt {dt}");
        let t = &r.nodes["tank"];
        p_ref = equilibrium_tank(t.density[0] * V_TANK, t.pressure[0], mdot, heat, vapor, 2.0);
        let p_end = *t.pressure.last().unwrap();
        errors.push(p_end / p_ref - 1.0);
        ends.push(p_end);
        // The tank stays on the saturation curve: two-phase at T_sat(P).
        let f = n2o();
        for (k, q) in t.quality.as_ref().unwrap().iter().enumerate() {
            assert!(*q > 0.0 && *q < 1.0, "{phase} dt {dt} sample {k}: x = {q}");
            let tsat = f.saturation(t.pressure[k]).unwrap().tsat;
            assert!(
                (t.temperature[k] / tsat - 1.0).abs() < 1e-9,
                "{phase} dt {dt} sample {k}: T {} vs Tsat {tsat} K",
                t.temperature[k]
            );
        }
        // Mass and energy close at every step to the solve tolerance
        // (tolerance 1e-9; measured ≤ 1.2e-11 of ṁ·h_fg).
        let e = worst_energy_closure(&r, dt, mdot, heat, vapor);
        assert!(e < 1e-9, "{phase} dt {dt}: energy closure {e:e}");
        for k in 1..t.density.len() {
            let dm = (t.density[k] - t.density[k - 1]) * V_TANK / dt;
            assert!(
                (dm + mdot).abs() < 1e-9 * mdot,
                "{phase} dt {dt}: mass {dm}"
            );
        }
        if vapor {
            let drawn = r.branches["out"].flow.drawn_quality.as_ref().unwrap();
            assert!(drawn.iter().all(|x| *x == 1.0), "{drawn:?}");
        }
    }
    let rich = (2.0 * ends[2] - ends[1]) / p_ref - 1.0;
    (errors, rich)
}

/// Liquid drawn at 0.3 kg/s from saturated N₂O at 48 bar, x = 0.02, for 2 s.
/// The tank stays saturated, P follows the equilibrium curve with the
/// first-order error of backward Euler (ratio 2.00 per halving; 3.4e-4,
/// 1.7e-4, 8.5e-5 relative measured), and the extrapolated solution meets
/// the RK4 reference to 2e-7 relative.
#[test]
fn liquid_draw_drains_a_saturated_tank_along_the_equilibrium_curve() {
    let (e, rich) = convergence(0.02, 0.3, 0.0, "liquid");
    for w in e.windows(2) {
        assert!((w[0] / w[1] - 2.0).abs() < 0.02, "first order: {e:?}");
    }
    assert!(e[2].abs() < 1e-4, "{e:?}");
    assert!(rich.abs() < 1e-6, "Richardson {rich:e}");
}

/// Self-pressurization with venting: 20 kW into a tank at x = 0.3 while
/// 0.02 kg/s of saturated vapor leaves.  The pressure rises from 48 to
/// 54.7 bar, on the equilibrium curve (ratio 2.00 per halving; 3.0e-5,
/// 1.5e-5, 7.5e-6 relative measured; extrapolated 1.3e-8).
#[test]
fn vapor_draw_vents_a_heated_tank_along_the_equilibrium_curve() {
    let (e, rich) = convergence(0.3, 0.02, 2.0e4, "vapor");
    for w in e.windows(2) {
        assert!((w[0] / w[1] - 2.0).abs() < 0.02, "first order: {e:?}");
    }
    assert!(e[2].abs() < 1e-5, "{e:?}");
    assert!(rich.abs() < 1e-7, "Richardson {rich:e}");
}

/// Tank → flow source → receiver: a closed system of two rigid volumes
/// (the receiver's second branch carries no flow).  Total mass and internal
/// energy are conserved, and the receiver gains ṁ·h_f(P_tank) per second
/// with a liquid draw, ṁ·h_tank without one.
fn receiver(draw: bool) -> TransientResult {
    let mut feed = json!({ "id": "feed", "from": "tank", "to": "rx", "initialMdot": 0.2,
        "component": { "type": "flowSource", "massFlow": 0.2 } });
    if draw {
        feed["draw"] = json!({ "from": "liquid" });
    }
    transient_json(json!({
        "settings": settings(0.05, 1.0),
        "fluid": heos_n2o(),
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 4.8e6, "quality": 0.1, "volume": V_TANK },
            { "id": "rx", "type": "internal", "pressure": 2.0e6, "temperature": 290.0, "volume": 0.02 },
            { "id": "amb", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 }
        ],
        "branches": [
            feed,
            { "id": "shut", "from": "rx", "to": "amb", "initialMdot": 0.0,
              "component": { "type": "flowSource", "massFlow": 0.0 } }
        ]
    }))
}

#[test]
fn the_receiver_takes_the_drawn_enthalpy_and_energy_is_conserved() {
    let f = n2o();
    for draw in [false, true] {
        let r = receiver(draw);
        assert!(r.converged);
        let (tk, rx) = (&r.nodes["tank"], &r.nodes["rx"]);
        let (ut, ur) = (
            tk.properties.internal_energy.as_ref().unwrap(),
            rx.properties.internal_energy.as_ref().unwrap(),
        );
        let ht = tk.properties.enthalpy.as_ref().unwrap();
        let total = |k: usize| tk.density[k] * V_TANK * ut[k] + rx.density[k] * 0.02 * ur[k];
        let mass = |k: usize| tk.density[k] * V_TANK + rx.density[k] * 0.02;
        for k in 1..r.times.len() {
            // Conserved to the solve tolerance (1e-9) of the step's
            // enthalpy throughput ṁ·h·dt ≈ 2e3 J.
            assert!(
                (total(k) - total(0)).abs() < 1e-9 * total(0).abs().max(1e5),
                "U, sample {k}"
            );
            assert!((mass(k) / mass(0) - 1.0).abs() < 1e-12, "m, sample {k}");
            let gain = (rx.density[k] * ur[k] - rx.density[k - 1] * ur[k - 1]) * 0.02 / 0.05;
            let h_in = if draw {
                f.saturation(tk.pressure[k]).unwrap().hf
            } else {
                ht[k]
            };
            assert!(
                (gain / (0.2 * h_in) - 1.0).abs() < 1e-8,
                "draw {draw} sample {k}: {gain} W vs {} W",
                0.2 * h_in
            );
        }
        let drawn = r.branches["feed"].flow.drawn_quality.as_ref();
        assert_eq!(drawn.is_some(), draw);
        if let Some(q) = drawn {
            assert!(q.iter().all(|x| *x == 0.0), "{q:?}");
        }
    }
}

/// Reverse flow into the tank through the drawing end carries the
/// receiver's state, exactly as without a draw.
#[test]
fn inflow_through_a_drawing_end_carries_the_upstream_state() {
    let run = |draw: bool| {
        let mut v = tank(0.1, 1.0, 0.02, -0.05, 0.0, draw.then_some("liquid"));
        v["nodes"][1] =
            json!({ "id": "sink", "type": "boundary", "pressure": 6.0e6, "temperature": 280.0 });
        transient_json(v)
    };
    let (a, b) = (run(false), run(true));
    assert!(a.converged && b.converged);
    assert_eq!(a.nodes["tank"].pressure, b.nodes["tank"].pressure);
    assert_eq!(
        a.nodes["tank"].properties.enthalpy,
        b.nodes["tank"].properties.enthalpy
    );
    let hd = b.branches["out"].flow.drawn_enthalpy.as_ref().unwrap();
    assert!(hd.iter().skip(1).all(|h| h.is_nan()), "{hd:?}");
}

/// A steady node stores nothing, so the draw has nothing to separate: the
/// steady solution is bit-identical with and without it.
#[test]
fn a_steady_solve_ignores_the_draw() {
    let net = |draw: bool| {
        let mut line = json!({ "id": "line", "from": "a", "to": "b", "initialMdot": 0.1,
            "component": { "type": "orifice", "area": 1e-5, "cd": 0.7 } });
        if draw {
            line["draw"] = json!({ "from": "liquid" });
        }
        json!({
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
            "fluid": heos_n2o(),
            "nodes": [
                { "id": "src", "type": "boundary", "pressure": 5.0e6, "temperature": 280.0 },
                { "id": "a", "type": "internal", "pressure": 4.8e6, "temperature": 280.0 },
                { "id": "b", "type": "boundary", "pressure": 3.0e6, "temperature": 280.0 }
            ],
            "branches": [
                { "id": "feed", "from": "src", "to": "a", "initialMdot": 0.1,
                  "component": { "type": "orifice", "area": 1e-5, "cd": 0.7 } },
                line
            ]
        })
    };
    let (a, b) = (steady_json(net(false)), steady_json(net(true)));
    assert!(a.converged && b.converged);
    assert_eq!(
        a.branches["line"].mdot.to_bits(),
        b.branches["line"].mdot.to_bits()
    );
    assert_eq!(
        a.nodes["a"].pressure.to_bits(),
        b.nodes["a"].pressure.to_bits()
    );
}

/// Liquid drawn until the liquid is gone: 1 kg/s from 5 L at x = 0.7, which
/// holds 0.29 kg of liquid.  Each step may draw at most the liquid the tank
/// holds at its start; the step that would take more delivers that
/// inventory as liquid and the rest as the tank mixture.  From then on the
/// tank rides the saturated-vapor line (expanding N₂O vapor condenses), and
/// the draw takes the condensate and vapor it holds.  The pressure falls
/// monotonically, with no overdraw spike, and mass and energy close at
/// every step.
#[test]
fn a_liquid_draw_runs_dry_without_overdrawing() {
    let (mdot, dt) = (1.0, 0.1);
    let r = transient_json(tank(dt, 0.6, 0.7, mdot, 0.0, Some("liquid")));
    assert!(r.converged);
    let f = n2o();
    let t = &r.nodes["tank"];
    let q = t.quality.as_ref().unwrap();
    let h = t.properties.enthalpy.as_ref().unwrap();
    let u = t.properties.internal_energy.as_ref().unwrap();
    let flow = &r.branches["out"].flow;
    let (hd, xd) = (
        flow.drawn_enthalpy.as_ref().unwrap(),
        flow.drawn_quality.as_ref().unwrap(),
    );
    let mut short = None;
    for k in 1..t.pressure.len() {
        assert!(
            t.pressure[k] < t.pressure[k - 1],
            "sample {k}: {:?}",
            t.pressure
        );
        let storage = (t.density[k] * u[k] - t.density[k - 1] * u[k - 1]) * V_TANK / dt;
        assert!(
            (storage + mdot * hd[k]).abs() < 1e-9 * mdot * h[k].abs(),
            "sample {k}: {storage} W vs {} W",
            -mdot * hd[k]
        );
        let liquid = (1.0 - q[k - 1]) * t.density[k - 1] * V_TANK; // kg
        if liquid >= mdot * dt {
            assert_eq!(xd[k], 0.0, "sample {k}");
        } else {
            short.get_or_insert(k);
            // The liquid share of the stream is the step-start inventory:
            // h_d = f·h_f + (1 − f)·h with f = m_L/(ṁ·dt).
            let hf = f.saturation(t.pressure[k]).unwrap().hf;
            let share = (h[k] - hd[k]) / (h[k] - hf);
            assert!(
                (share / (liquid / (mdot * dt)) - 1.0).abs() < 1e-9,
                "sample {k}: share {share}, inventory {liquid} kg"
            );
            assert!(xd[k] > 0.0 && xd[k] < 1.0, "sample {k}: {}", xd[k]);
        }
    }
    assert_eq!(short, Some(3), "{q:?}");
}

/// The N₂O feed with a liquid draw: the feed line takes saturated liquid at
/// the run-tank pressure at every step, not the tank's 2 %-quality mixture.
#[test]
fn the_n2o_feed_line_takes_saturated_liquid() {
    let mut v = serde_json::to_value(example("n2o-self-pressurizing-feed")).unwrap();
    v["fluid"] = heos_n2o();
    let r = transient_json(v);
    assert!(r.converged);
    let f = n2o();
    let feed = &r.branches["feedLine"].flow;
    let (hd, xd) = (
        feed.drawn_enthalpy.as_ref().unwrap(),
        feed.drawn_quality.as_ref().unwrap(),
    );
    let tank = &r.nodes["runTank"];
    for k in 0..r.times.len() {
        assert_eq!(xd[k], 0.0, "sample {k}");
        let hf = f.saturation(tank.pressure[k]).unwrap().hf;
        assert_eq!(hd[k].to_bits(), hf.to_bits(), "sample {k}");
        assert!(tank.quality.as_ref().unwrap()[k] > 0.0);
    }
}

fn issues(v: Value) -> Vec<String> {
    validate_network(&cfg(v))
}

#[test]
fn a_draw_needs_an_internal_real_fluid_node_and_a_supported_component() {
    let base = tank(0.1, 1.0, 0.02, 0.1, 0.0, None);
    let with = |f: &dyn Fn(&mut Value)| {
        let mut v = base.clone();
        f(&mut v);
        issues(v)
    };
    assert!(with(&|v| v["branches"][0]["draw"] = json!({ "from": "liquid" })).is_empty());
    let m = with(&|v| v["branches"][0]["draw"] = json!({ "to": "vapor" }));
    assert_eq!(
        m,
        [
            "Branch out draw.to: node sink is a boundary. A boundary holds the state you give it; set its quality to 0 or 1 instead"
        ]
    );
    let m = with(&|v| {
        v["branches"][0]["draw"] = json!({ "from": "liquid" });
        v["fluid"] = json!({ "model": "incompressible", "params": { "rho": 800.0, "mu": 1e-3, "cp": 2000.0 } });
        v["nodes"][0] = json!({ "id": "tank", "type": "internal", "pressure": 4.8e6, "temperature": 280.0, "volume": V_TANK });
    });
    assert_eq!(
        m,
        [
            "Branch out draw.from: node tank holds a incompressible fluid. A phase can only be drawn from a realFluid node"
        ]
    );
    let m = with(&|v| {
        v["branches"][0]["draw"] = json!({ "from": "liquid" });
        v["branches"][0]["component"] =
            json!({ "type": "regulator", "setPressure": 3e6, "maxCdA": 1e-5 });
    });
    assert_eq!(
        m,
        [
            "Branch out: a regulator branch cannot draw a phase. Draw through a pipe, restriction, valve, flow source, injector or nozzle"
        ]
    );
}

#[test]
fn draw_round_trips_through_the_text_format() {
    let mut v = tank(0.1, 1.0, 0.02, 0.1, 0.0, Some("vapor"));
    v["meta"] = json!({ "name": "t", "version": 2 });
    let config = cfg(v);
    let text = openflume_core::text::serialize_text(&config);
    assert!(
        text.contains(r#""initialMdot":0.1,"draw":{"from":"vapor"},"massFlow":0.1"#),
        "{text}"
    );
    let back = openflume_core::text::parse_text(&text).config.unwrap();
    assert_eq!(back.branches[0].draw, config.branches[0].draw);
}

/// The analytic Jacobian of a network with both draws against finite
/// differences: liquid drawn through a pipe into a two-phase manifold and an
/// injector, vapor vented through an orifice (homogeneous-equilibrium row on
/// the saturated-vapor isentrope).  Tolerances as in
/// `analytic_jacobian.rs`: 1e-4 relative on P and ṁ columns, 5e-2 on h
/// columns (the production FD is the inaccurate side there), 1e-9 of the
/// row scale absolute.  The analytic pipe row holds μ frozen (see
/// `state_ph_dual`); the friction factor's μ dependence it drops is inside
/// these tolerances.  The third case starts the tank at x = 0.995 with a
/// step of 0.05 s, so the liquid draw exceeds the step-start inventory and
/// the stream is the inventory-limited blend.
#[test]
fn the_draw_jacobian_matches_finite_differences() {
    for (momentum_flux, quality, dt) in [
        (false, 0.05, 0.01),
        (true, 0.05, 0.01),
        (false, 0.995, 0.05),
    ] {
        let mut s = settings(dt, dt);
        s["momentumFlux"] = json!(momentum_flux);
        let config = cfg(json!({
            "settings": s,
            "fluid": heos_n2o(),
            "nodes": [
                { "id": "tank", "type": "internal", "pressure": 4.8e6, "quality": quality, "volume": V_TANK },
                { "id": "manifold", "type": "internal", "pressure": 4.6e6, "quality": 0.01, "volume": 2e-5 },
                { "id": "chamber", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 },
                { "id": "vent", "type": "boundary", "pressure": 1.0e5, "temperature": 290.0 }
            ],
            "branches": [
                { "id": "feed", "from": "tank", "to": "manifold", "initialMdot": 0.3, "draw": { "from": "liquid" },
                  "component": { "type": "pipe", "length": 1.0, "diameter": 0.0109, "roughness": 1.5e-6, "frictionFactor": 0.02 } },
                { "id": "inj", "from": "manifold", "to": "chamber", "initialMdot": 0.3,
                  "component": { "type": "injector", "area": 1.2e-5, "cd": 0.66 } },
                { "id": "vent", "from": "tank", "to": "vent", "initialMdot": 0.01, "draw": { "from": "vapor" },
                  "component": { "type": "orifice", "area": 2e-6, "cd": 0.6 } }
            ]
        }));
        let ctx = build_solver_context(&config).unwrap();
        let state = create_initial_state(&ctx, &config).unwrap();
        let p = probe_jacobians(
            &ctx,
            &state,
            ProbeOptions {
                dt: Some(dt),
                t: Some(dt),
                prev_state: Some(&state),
            },
            None,
        )
        .unwrap();
        let (hy, fd) = (p.hybrid.to_rows(), p.fd.to_rows());
        let n = p.x.len();
        let h0 = ctx.n_int + ctx.n_branch;
        for i in 0..n {
            let scale = (0..n)
                .map(|k| hy[i][k].abs().max(fd[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let (a, b) = (hy[i][k], fd[i][k]);
                let rel = if k >= h0 { 5e-2 } else { 1e-4 };
                let tol = (1e-9 * scale).max(rel * a.abs().max(b.abs()));
                assert!(
                    (a - b).abs() <= tol,
                    "momentumFlux {momentum_flux}, row {i} col {k}: hybrid {a:e} fd {b:e}"
                );
            }
        }
    }
}
