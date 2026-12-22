//! Two-zone (liquid + ullage) tanks.
//!
//! Reference for the equilibrium limit: the equilibrium tank of Zimmerman,
//! Waxman, Cantwell & Zilliac, "Review and Evaluation of Models for
//! Self-Pressurizing Propellant Tank Dynamics", AIAA 2013-4045,
//! doi:10.2514/6.2013-4045, integrated by RK4 on HEOS saturation
//! properties as in `phase_draw.rs`.  A two-zone tank whose zones are both
//! saturated at the tank pressure is that tank: instant separation keeps
//! the liquid at x_L ≤ 0 and the ullage at x_U ≥ 1, and with both zones on
//! the saturation lines the surface heat transfer vanishes.

mod support;

use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::schema::{TankTransientResult, TransientResult};
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, transient_json};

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

/// A 5 L spherical N₂O tank at 48 bar, liquid fill `fill`, both zones
/// saturated, drained from the liquid by a flow source of `mdot` \[kg/s\]
/// into a 20 bar boundary, with `heat` \[W\] into the liquid and surface
/// coefficients `h` \[W/(m²·K)\] on both sides.
fn tank(dt: f64, end: f64, fill: f64, mdot: f64, heat: f64, h: f64) -> Value {
    json!({
        "settings": settings(dt, end),
        "fluid": heos_n2o(),
        "nodes": [
            { "id": "liq", "type": "internal", "pressure": 4.8e6, "quality": 0.0,
              "volume": fill * V_TANK, "heatInput": heat },
            { "id": "ull", "type": "internal", "pressure": 4.8e6, "quality": 1.0,
              "volume": (1.0 - fill) * V_TANK },
            { "id": "sink", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 }
        ],
        "tanks": [
            { "id": "run", "type": "twoZone", "liquid": "liq", "ullage": "ull",
              "geometry": { "shape": "sphere" }, "fillLimits": [0.02, 0.98],
              "interface": { "liquidSide": { "law": "constant", "h": h },
                             "vaporSide": { "law": "constant", "h": h } },
              "acceleration": 9.80665 }
        ],
        "branches": [
            { "id": "out", "from": "liq", "to": "sink", "initialMdot": mdot,
              "component": { "type": "flowSource", "massFlow": mdot } }
        ]
    })
}

fn tank_of<'a>(r: &'a TransientResult, id: &str) -> &'a TankTransientResult {
    &r.tanks.as_ref().expect("tanks result")[id]
}

/// U(m, P) \[J\] partials of the saturated tank and h_f, h_g \[J/kg\].
struct Sat {
    du_dm: f64,
    du_dp: f64,
    hf: f64,
}

fn sat(f: &RealFluid, m: f64, p: f64) -> Sat {
    let parts = |p: f64| {
        let s = f.saturation(p).unwrap();
        let (vf, vg) = (1.0 / s.rhof, 1.0 / s.rhog);
        (s.uf, vf, (s.ug - s.uf) / (vg - vf))
    };
    let (uf, vf, r) = parts(p);
    // Central differences of the saturation curve over ±1e-6·P: truncation
    // O(1e-12) and round-off O(1e-10) relative.
    let dp = 1e-6 * p;
    let (uf1, vf1, r1) = parts(p + dp);
    let (uf0, vf0, r0) = parts(p - dp);
    Sat {
        du_dm: uf - vf * r,
        du_dp: m * (uf1 - uf0) / (2.0 * dp) + (V_TANK - m * vf) * (r1 - r0) / (2.0 * dp)
            - m * (vf1 - vf0) / (2.0 * dp) * r,
        hf: f.saturation(p).unwrap().hf,
    }
}

/// RK4 (4000 steps) of the equilibrium tank drained of saturated liquid
/// from (m0, P0) to `end` \[s\], with `heat` \[W\] into it: P(end) \[Pa\].
fn equilibrium_tank(m0: f64, p0: f64, mdot: f64, heat: f64, end: f64) -> f64 {
    let f = n2o();
    let rate = |m: f64, p: f64| {
        let s = sat(&f, m, p);
        (-mdot * s.hf + heat + mdot * s.du_dm) / s.du_dp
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

/// Tank mass \[kg\] and internal energy \[J\] at sample `k`: the sums over
/// the two zones at their published volumes.
fn inventory(r: &TransientResult, k: usize) -> (f64, f64) {
    let mut m = 0.0;
    let mut u = 0.0;
    for id in ["liq", "ull"] {
        let n = &r.nodes[id];
        let v = n.volume.as_ref().expect("zone volume")[k];
        let uk = n.properties.internal_energy.as_ref().unwrap()[k];
        m += n.density[k] * v;
        u += n.density[k] * v * uk;
    }
    (m, u)
}

/// Per step, the tank's mass and energy balance: |Δm/dt + ṁ| over ṁ and
/// |ΔU/dt − (−ṁ h_L + Q)| over ṁ·h_fg, with h_L the liquid zone's
/// published enthalpy (the outflow carries the zone state).  The exchange
/// terms cancel between the zones at every iterate, so the tank closes to
/// the zone rows' residuals.
fn worst_closure(r: &TransientResult, dt: f64, mdot: f64, heat: f64) -> (f64, f64) {
    let f = n2o();
    let hl = r.nodes["liq"].properties.enthalpy.as_ref().unwrap();
    let (mut wm, mut we) = (0.0_f64, 0.0_f64);
    for k in 1..r.times.len() {
        let (m1, u1) = inventory(r, k);
        let (m0, u0) = inventory(r, k - 1);
        let s = f.saturation(r.nodes["liq"].pressure[k]).unwrap();
        wm = wm.max(((m1 - m0) / dt + mdot).abs() / mdot);
        we = we.max((((u1 - u0) / dt - (-mdot * hl[k] + heat)) / (mdot * (s.hg - s.hf))).abs());
    }
    (wm, we)
}

/// P(2 s) of the two-zone tank against the equilibrium tank at dt = 0.1,
/// 0.05 and 0.025 s: the relative errors, and that of the Richardson
/// extrapolation 2·P(dt/2) − P(dt) of the two finest.
fn convergence(fill: f64, mdot: f64, heat: f64, h: f64) -> (Vec<f64>, f64) {
    let mut errors = Vec::new();
    let mut ends = Vec::new();
    let mut p_ref = 0.0;
    for dt in [0.1, 0.05, 0.025] {
        let r = transient_json(tank(dt, 2.0, fill, mdot, heat, h));
        assert!(r.converged, "dt {dt}");
        let (m0, _) = inventory(&r, 0);
        let p0 = r.nodes["liq"].pressure[0];
        p_ref = equilibrium_tank(m0, p0, mdot, heat, 2.0);
        let p_end = *r.nodes["ull"].pressure.last().unwrap();
        errors.push(p_end / p_ref - 1.0);
        ends.push(p_end);
        // Both zones stay on their saturation lines at the tank pressure.
        let f = n2o();
        let t = tank_of(&r, "run");
        for k in 0..r.times.len() {
            let p = r.nodes["ull"].pressure[k];
            assert_eq!(p, r.nodes["liq"].pressure[k], "FLAT, sample {k}");
            let tsat = f.saturation(p).unwrap().tsat;
            for id in ["liq", "ull"] {
                let tk = r.nodes[id].temperature[k];
                assert!(
                    (tk / tsat - 1.0).abs() < 1e-9,
                    "dt {dt} {id} {k}: {tk} vs {tsat} K"
                );
            }
            assert!(t.separation_rate[k] >= 0.0 && t.rain_out_rate[k] >= 0.0);
        }
        let (wm, we) = worst_closure(&r, dt, mdot, heat);
        // Tolerance 1e-9: the zones' mass and energy rows are solved to
        // it, and the exchange cancels between them exactly.
        assert!(
            wm < 1e-9 && we < 1e-9,
            "dt {dt}: mass {wm:e}, energy {we:e}"
        );
    }
    let rich = (2.0 * ends[2] - ends[1]) / p_ref - 1.0;
    (errors, rich)
}

#[test]
fn the_tank_fixture_validates_and_round_trips_through_text() {
    let c = cfg(tank(0.1, 1.0, 0.8, 0.3, 0.0, 100.0));
    let issues = validate_network(&c);
    assert!(issues.is_empty(), "{issues:?}");
    let text = openflume_core::text::serialize_text(&c);
    assert!(text.contains("tank \"run\" twoZone data: "), "{text}");
    let back = openflume_core::text::parse_text(&text);
    assert!(back.errors.is_empty(), "{:?}", back.errors);
    assert_eq!(back.config.unwrap().tanks, c.tanks);
}

/// Saturated liquid drained at 0.3 kg/s from a 5 L tank at 80 % fill, for
/// 2 s.  The liquid flashes and the expanding ullage condenses; separation
/// and rain-out keep both zones saturated, so the tank follows the
/// equilibrium curve with the first-order error of backward Euler.
#[test]
fn a_drained_saturated_tank_follows_the_equilibrium_curve() {
    for h in [0.0, 1e3] {
        let (e, rich) = convergence(0.8, 0.3, 0.0, h);
        for w in e.windows(2) {
            assert!((w[0] / w[1] - 2.0).abs() < 0.02, "first order: {e:?}");
        }
        assert!(rich.abs() < 1e-6, "Richardson {rich:e}");
    }
}

/// A single lumped node holding the two-zone tank's mass at its initial
/// quality, drawing saturated liquid (`draw: "liquid"`) at `mdot` with
/// `heat` into it.
fn lumped(dt: f64, end: f64, fill: f64, mdot: f64, heat: f64) -> TransientResult {
    let f = n2o();
    let s = f.saturation(4.8e6).unwrap();
    let (ml, mu) = (s.rhof * fill * V_TANK, s.rhog * (1.0 - fill) * V_TANK);
    let quality = mu / (ml + mu);
    transient_json(json!({
            "settings": settings(dt, end),
            "fluid": heos_n2o(),
            "nodes": [
                { "id": "tank", "type": "internal", "pressure": 4.8e6, "quality": quality,
                  "volume": V_TANK, "heatInput": heat },
                { "id": "sink", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 }
            ],
            "branches": [
                { "id": "out", "from": "tank", "to": "sink", "initialMdot": mdot, "draw": { "from": "liquid" },
                  "component": { "type": "flowSource", "massFlow": mdot } }
            ]
    }))
}

/// The drain of the equilibrium test from a single lumped node that draws
/// saturated liquid.  Both are backward Euler of the same equilibrium
/// tank: mass, energy and volume fixed, both phases saturated at the
/// end-of-step pressure.  At every step and every dt the pressures agree
/// to the solve tolerance (1e-9; bar 1e-8 relative).
#[test]
fn a_drained_two_zone_tank_steps_like_a_lumped_tank_with_a_liquid_draw() {
    for dt in [0.1, 0.05] {
        let two = transient_json(tank(dt, 1.0, 0.8, 0.3, 0.0, 0.0));
        let one = lumped(dt, 1.0, 0.8, 0.3, 0.0);
        assert!(two.converged && one.converged);
        for k in 0..two.times.len() {
            let (a, b) = (two.nodes["ull"].pressure[k], one.nodes["tank"].pressure[k]);
            assert!(
                (a / b - 1.0).abs() < 1e-8,
                "dt {dt} sample {k}: {a} vs {b} Pa"
            );
        }
    }
}

/// Equilibrium limit of a heated tank: 20 kW into the liquid of a drained
/// tank.  The liquid boils and the separated vapor raises the pressure,
/// which compresses the ullage above saturation; only surface heat
/// transfer brings it back to T_s.  As h_l = h_v = h grows the two-zone
/// pressure approaches the lumped equilibrium tank's at the same dt, with
/// a gap that falls as 1/h once the surface time constant is below the
/// step: measured 1.3e-4, 1.5e-5, 1.5e-6 and 1.5e-7 relative at h = 1e5 to
/// 1e8 W/(m²·K), ratios 8.99, 9.89, 9.99; from 1e6 on within 2 % of 10 per
/// decade.
#[test]
fn a_heated_tank_approaches_the_lumped_tank_as_the_surface_coefficient_grows() {
    let dt = 0.05;
    let one = lumped(dt, 1.0, 0.8, 0.3, 2.0e4);
    assert!(one.converged);
    let p_ref = *one.nodes["tank"].pressure.last().unwrap();
    let mut gaps = Vec::new();
    for h in [1e5, 1e6, 1e7, 1e8] {
        let two = transient_json(tank(dt, 1.0, 0.8, 0.3, 2.0e4, h));
        assert!(two.converged, "h {h}");
        gaps.push(*two.nodes["ull"].pressure.last().unwrap() / p_ref - 1.0);
    }
    for w in gaps[1..].windows(2) {
        assert!((w[0] / w[1] / 10.0 - 1.0).abs() < 0.02, "1/h: {gaps:?}");
    }
    assert!(gaps[0] > 0.0 && gaps[3].abs() < 2e-7, "{gaps:?}");
}

/// The ullage of `fluid`-filled tank compressed by `mdot` \[kg/s\] of
/// subcooled liquid at 270 K pumped into the liquid, the ullage
/// superheated at 300 K, surface coefficients `h` \[W/(m²·K)\].
fn compressed(dt: f64, end: f64, mdot: f64, h: f64) -> Value {
    json!({
        "settings": settings(dt, end),
        "fluid": heos_n2o(),
        "nodes": [
            { "id": "sup", "type": "boundary", "pressure": 8.0e6, "temperature": 270.0 },
            { "id": "liq", "type": "internal", "pressure": 4.0e6, "temperature": 270.0,
              "volume": 0.8 * V_TANK },
            { "id": "ull", "type": "internal", "pressure": 4.0e6, "temperature": 300.0,
              "volume": 0.2 * V_TANK }
        ],
        "tanks": [
            { "id": "run", "type": "twoZone", "liquid": "liq", "ullage": "ull",
              "geometry": { "shape": "verticalCylinder", "diameter": 0.15 }, "fillLimits": [0.02, 0.98],
              "interface": { "liquidSide": { "law": "constant", "h": h },
                             "vaporSide": { "law": "constant", "h": h } },
              "acceleration": 9.80665 }
        ],
        "branches": [
            { "id": "in", "from": "sup", "to": "liq", "initialMdot": mdot,
              "component": { "type": "flowSource", "massFlow": mdot } }
        ]
    })
}

/// The pressure \[Pa\] of N₂O at density `rho` on the isentrope `s`, by the
/// secant method on HEOS (P, s) states (converged to 1e-12 relative).
fn isentrope_pressure(f: &RealFluid, rho: f64, s: f64, p_guess: f64) -> f64 {
    let g = |p: f64| f.state_ps(p, s).unwrap().rho - rho;
    let (mut p0, mut p1) = (p_guess, p_guess * 1.01);
    let (mut g0, mut g1) = (g(p0), g(p1));
    for _ in 0..50 {
        let p2 = p1 - g1 * (p1 - p0) / (g1 - g0);
        (p0, g0) = (p1, g1);
        p1 = p2;
        g1 = g(p1);
        if (p1 - p0).abs() < 1e-12 * p1 {
            break;
        }
    }
    p1
}

/// Adiabatic limit: no surface heat transfer, a subcooled liquid and a
/// superheated ullage (no separation, no rain-out).  The ullage keeps its
/// mass and is compressed by the boundary work alone, du = −P dv, so it
/// follows its isentrope: P(2 s) against the HEOS isentrope at the
/// ullage's final density, first order in dt (backward Euler; ratio
/// within 5 % of 2 per halving), below 2e-4 at dt = 0.025 s, and the
/// Richardson extrapolation 2e(dt/2) − e(dt) of the errors of the two
/// finest steps within 1e-6.
#[test]
fn an_adiabatic_ullage_is_compressed_along_its_isentrope() {
    let f = n2o();
    let mut errors = Vec::new();
    for dt in [0.1, 0.05, 0.025] {
        let r = transient_json(compressed(dt, 2.0, 0.1, 0.0));
        assert!(r.converged, "dt {dt}");
        let u = &r.nodes["ull"];
        let t = tank_of(&r, "run");
        assert!(t.separation_rate.iter().all(|v| *v == 0.0));
        assert!(t.rain_out_rate.iter().all(|v| *v == 0.0));
        assert!(t.evaporation_rate.iter().all(|v| *v == 0.0));
        let v = u.volume.as_ref().unwrap();
        let m0 = u.density[0] * v[0];
        let n = r.times.len() - 1;
        // The ullage mass is constant to round-off.
        assert!((u.density[n] * v[n] / m0 - 1.0).abs() < 1e-12);
        let s0 = f.entropy(u.pressure[0], u.temperature[0]).unwrap();
        let p_ref = isentrope_pressure(&f, u.density[n], s0, u.pressure[n]);
        errors.push(u.pressure[n] / p_ref - 1.0);
    }
    for w in errors.windows(2) {
        assert!((w[0] / w[1] - 2.0).abs() < 0.05, "first order: {errors:?}");
    }
    assert!(errors[2].abs() < 2e-4, "{errors:?}");
    let rich = 2.0 * errors[2] - errors[1];
    assert!(rich.abs() < 1e-6, "Richardson {rich:e}");
}

/// With surface heat transfer the superheated ullage and the subcooled
/// liquid both exchange heat with the surface; vapor evaporates while the
/// ullage side dominates and condenses once compression raises T_s.  The
/// tank's mass is the supply's integral and its energy balance closes at
/// every step to the solve tolerance (1e-9 of ṁ·h_fg).
#[test]
fn surface_condensation_conserves_mass_and_energy() {
    let (dt, mdot) = (0.05, 0.1);
    let r = transient_json(compressed(dt, 2.0, mdot, 500.0));
    assert!(r.converged);
    let t = tank_of(&r, "run");
    let evap = &t.evaporation_rate;
    assert!(evap[1] > 0.0 && *evap.last().unwrap() < 0.0, "{evap:?}");
    assert!(t.q_vapor_side.iter().skip(1).all(|v| *v > 0.0));
    let f = n2o();
    let h_in = f.state_pt(8.0e6, 270.0).unwrap().h;
    for k in 1..r.times.len() {
        let (m1, u1) = inventory(&r, k);
        let (m0, u0) = inventory(&r, k - 1);
        assert!(
            ((m1 - m0) / dt / mdot - 1.0).abs() < 1e-9,
            "mass, sample {k}"
        );
        let s = f.saturation(r.nodes["ull"].pressure[k]).unwrap();
        let e = ((u1 - u0) / dt - mdot * h_in) / (mdot * (s.hg - s.hf));
        assert!(e.abs() < 1e-9, "energy, sample {k}: {e:e}");
    }
}

/// Analytic (dual) Jacobian of the tank columns and the exchange terms in
/// the zone rows against central/forward finite differences, at an
/// iterate with the separation and rain-out rows on their quality branch
/// (liquid at x = 0.01, ullage at x = 0.99), P_L ≠ P_U, so the surface heat
/// fluxes are nonzero, and a gas-ingestion flow of a third of the outflow,
/// so the outlet carries a blend of the two zones.  Once with a
/// `flowSource` outlet and once with a `resistance`, whose momentum row
/// carries the liquid head ρ_L·a·z(V_L).  Tolerance as `interfaces.rs`: 1e-5 relative with
/// a floor of 1e-8 of the row's largest entry.
#[test]
fn tank_jacobian_matches_finite_differences() {
    for outlet in [
        json!({ "type": "flowSource", "massFlow": 0.3 }),
        json!({ "type": "resistance", "k": 1.0, "area": 8.66e-6 }),
    ] {
        tank_jacobian_case(outlet);
    }
}

fn tank_jacobian_case(outlet: Value) {
    let mut doc = tank(0.05, 0.05, 0.8, 0.3, 1e3, 300.0);
    doc["nodes"][0]["quality"] = json!(0.01);
    doc["nodes"][1]["quality"] = json!(0.99);
    doc["branches"][0]["component"] = outlet;
    let config = cfg(doc);
    let ctx = build_solver_context(&config).unwrap();
    let prev = create_initial_state(&ctx, &config).unwrap();
    let mut state = prev.clone();
    state.node_p[0] = 4.79e6;
    state.node_p[1] = 4.795e6;
    state.iface_x[0] = -1e-5;
    state.tank_flows[0] = [0.01, 0.002, 0.1];
    let probe = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.05),
            t: Some(0.05),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = probe.x.len();
    // [P_L, P_U, ṁ, h_L, h_U, ṁ_b, ṁ_r, ṁ_g, x]
    assert_eq!(n, 9);
    let mut tank_entries = 0;
    for i in 0..n {
        let row_max = (0..n).map(|k| probe.fd[i][k].abs()).fold(0.0, f64::max);
        for k in 0..n {
            let (a, f) = (probe.hybrid[i][k], probe.fd[i][k]);
            let tol = (1e-5 * a.abs().max(f.abs())).max(1e-8 * row_max);
            assert!(
                (a - f).abs() <= tol,
                "J[{i}][{k}] analytic {a:e} vs FD {f:e}"
            );
            if ((5..8).contains(&i) || (5..8).contains(&k)) && a != 0.0 {
                tank_entries += 1;
            }
        }
    }
    assert!((0..n).any(|i| (0..n).any(|k| probe.hybrid[i][k] != probe.fd[i][k])));
    assert!(tank_entries >= 9, "{tank_entries}");
}

/// The liquid surface reaches the lower fill limit and the outlet ingests
/// ullage gas: a tank at 10 % fill drained at 0.3 kg/s reaches 5 % at
/// sample 14 (0.7 s).  From then on the tank reports `liquidDepleted` and a
/// gas-ingestion rate between 0 and the outflow, the liquid volume stays at
/// the limit (1e-9 of the fill range) while the outlet still takes liquid,
/// and falls below it only once the outlet takes gas alone (ṁ_g = ṁ_out)
/// and flashing shrinks the liquid.  The two zones share one pressure.
/// Every step converges, and the tank's mass and energy close per step to
/// 1e-9 of ṁ and of ṁ·h_fg with the outflow at the outlet's reported
/// stream enthalpy.
#[test]
fn the_outlet_ingests_ullage_gas_at_the_lower_fill_limit() {
    let (dt, mdot) = (0.05, 0.3);
    let mut doc = tank(dt, 1.5, 0.1, mdot, 0.0, 100.0);
    doc["tanks"][0]["fillLimits"] = json!([0.05, 0.98]);
    let r = transient_json(doc);
    assert!(r.converged);
    assert!(r.step_converged.as_ref().unwrap().iter().all(|c| *c));
    let t = tank_of(&r, "run");
    let first = t
        .liquid_depleted
        .iter()
        .position(|d| *d)
        .expect("reaches the limit");
    assert_eq!(first, 14, "{:?}", t.fill_fraction);
    assert!(t.fill_fraction[..first].iter().all(|f| *f > 0.05));
    assert!(t.gas_ingestion_rate[..first].iter().all(|g| *g == 0.0));
    let range = 0.98 - 0.05;
    let mut gas_only = 0;
    for k in first..r.times.len() {
        let g = t.gas_ingestion_rate[k];
        assert!(t.liquid_depleted[k] && !t.liquid_full[k], "sample {k}");
        assert!(g > 0.0 && g <= mdot * (1.0 + 1e-12), "sample {k}: {g}");
        if g < mdot * (1.0 - 1e-9) {
            assert!(
                (t.fill_fraction[k] - 0.05).abs() < 1e-9 * range,
                "sample {k}"
            );
        } else {
            gas_only += 1;
            assert!(t.fill_fraction[k] <= 0.05 + 1e-9 * range, "sample {k}");
        }
        let (pl, pu) = (r.nodes["liq"].pressure[k], r.nodes["ull"].pressure[k]);
        assert!((pl / pu - 1.0).abs() < 1e-9, "sample {k}");
    }
    assert!(gas_only > 0, "{:?}", t.gas_ingestion_rate);
    let f = n2o();
    let h_out = r.branches["out"]
        .flow
        .drawn_enthalpy
        .as_ref()
        .expect("outlet stream");
    for k in 1..r.times.len() {
        let (m1, u1) = inventory(&r, k);
        let (m0, u0) = inventory(&r, k - 1);
        assert!(
            ((m1 - m0) / dt / -mdot - 1.0).abs() < 1e-9,
            "mass, sample {k}"
        );
        let s = f.saturation(r.nodes["ull"].pressure[k]).unwrap();
        let e = ((u1 - u0) / dt + mdot * h_out[k]) / (mdot * (s.hg - s.hf));
        assert!(e.abs() < 1e-9, "energy, sample {k}: {e:e}");
    }
}

/// The liquid surface stops at the upper fill limit: subcooled liquid from
/// a 60 bar supply through an orifice (area 1e-5 m², Cd 0.7) fills
/// the tank from 80 % to the 85 % limit in 0.85 s.  From then on the tank
/// reports `liquidFull`, the liquid volume stays at the limit (to the stop
/// row's round-off of 1e-9 of the fill range), the adiabatic ullage keeps
/// its state and the pressure at the tank bottom (surface pressure plus
/// liquid head) rises to the supply pressure while the flow stops.  Every step converges.
#[test]
fn the_liquid_surface_stops_at_the_upper_fill_limit() {
    let mut doc = compressed(0.05, 3.0, 0.0, 0.0);
    doc["nodes"][0]["pressure"] = json!(6.0e6);
    doc["tanks"][0]["fillLimits"] = json!([0.02, 0.85]);
    doc["branches"][0] = json!({ "id": "in", "from": "sup", "to": "liq", "initialMdot": 0.0,
        "component": { "type": "orifice", "area": 1e-5, "cd": 0.7 } });
    let r = transient_json(doc);
    assert!(r.converged);
    assert!(r.step_converged.as_ref().unwrap().iter().all(|c| *c));
    let t = tank_of(&r, "run");
    let first = t
        .liquid_full
        .iter()
        .position(|d| *d)
        .expect("reaches the stop");
    assert_eq!(first, 18, "{:?}", t.fill_fraction);
    assert!(t.fill_fraction[..first].iter().all(|f| *f < 0.85));
    let n = r.times.len() - 1;
    for k in first..=n {
        assert!(
            (t.fill_fraction[k] - 0.85).abs() < 1e-9 * 0.83,
            "sample {k}"
        );
        assert!(t.liquid_full[k] && !t.liquid_depleted[k]);
        let (pk, p0) = (r.nodes["ull"].pressure[k], r.nodes["ull"].pressure[first]);
        assert!((pk / p0 - 1.0).abs() < 1e-12, "sample {k}: {pk} vs {p0} Pa");
    }
    let bottom = r.nodes["liq"].pressure[n] + t.liquid_head[n];
    assert!((bottom / 6.0e6 - 1.0).abs() < 1e-6, "{bottom} Pa");
    let flow = &r.branches["in"].mdot;
    assert!(flow.last().unwrap().abs() < 1e-6 * flow[1], "{flow:?}");
}

fn issues(v: Value) -> Vec<String> {
    validate_network(&cfg(v))
}

fn has(issues: &[String], text: &str) -> bool {
    issues.iter().any(|m| m.contains(text))
}

#[test]
fn tank_validation_names_each_problem() {
    let base = || tank(0.1, 1.0, 0.8, 0.3, 0.0, 100.0);

    let mut v = base();
    v["settings"]["mode"] = json!("steady");
    assert!(has(&issues(v), "Tank run needs a transient solve"));

    let mut v = base();
    v["tanks"][0]["ullage"] = json!("liq");
    assert!(has(
        &issues(v),
        "Tank run: liquid and ullage must be two different nodes"
    ));

    let mut v = base();
    v["tanks"][0]["ullage"] = json!("sink");
    assert!(has(
        &issues(v),
        "Tank run: node sink must be an internal node"
    ));

    let mut v = base();
    v["tanks"][0]["ullage"] = json!("nowhere");
    assert!(has(&issues(v), "Tank run references missing node: nowhere"));

    let mut v = base();
    let again = v["tanks"][0].clone();
    v["tanks"].as_array_mut().unwrap().push(again);
    assert!(has(&issues(v.clone()), "Duplicate tank id: run"));
    v["tanks"][1]["id"] = json!("other");
    let found = issues(v);
    assert!(
        has(&found, "Tank other: node liq already belongs to tank run"),
        "{found:?}"
    );

    let mut v = base();
    v["fluids"] = json!({ "water": { "model": "incompressible", "preset": "water" } });
    v["nodes"][1]["fluid"] = json!("water");
    v["nodes"][1]["temperature"] = json!(300.0);
    v["nodes"][1].as_object_mut().unwrap().remove("quality");
    let found = issues(v);
    assert!(
        has(&found, "Tank run: node ull must hold a realFluid"),
        "{found:?}"
    );
    assert!(
        has(
            &found,
            "Tank run: liquid and ullage must hold the same fluid"
        ),
        "{found:?}"
    );

    let mut v = base();
    v["interfaces"] = json!([{ "id": "d", "type": "diaphragm", "from": "ull", "to": "sink",
        "area": 1e-3, "minPosition": -0.1, "maxPosition": 0.1 }]);
    assert!(has(
        &issues(v),
        "Tank run: node ull is bounded by an interface; the tank sets its volume"
    ));

    let mut v = base();
    v["nodes"][0]["compliance"] = json!(1e-12);
    assert!(has(&issues(v), "Tank run: node liq has a wall compliance"));

    let mut v = base();
    v["tanks"][0]["interface"]["vaporSide"]["h"] = json!(-1.0);
    assert!(has(
        &issues(v),
        "Tank run interface.vaporSide.h must be a non-negative finite number"
    ));

    let mut v = base();
    v["tanks"][0]["geometry"] = json!({ "shape": "verticalCylinder", "diameter": 0.0 });
    assert!(has(
        &issues(v),
        "Tank run geometry.diameter must be a positive finite number"
    ));

    let mut v = base();
    v["tanks"][0]["geometry"] =
        json!({ "shape": "table", "points": [[0.0, 0.1, 0.0], [0.5, 0.2, 0.1]] });
    assert!(has(
        &issues(v),
        "Tank run geometry points must be at least 2"
    ));

    let mut v = base();
    v["tanks"][0]["fillLimits"] = json!([0.85, 0.95]);
    assert!(has(
        &issues(v),
        "Tank run fillLimits must satisfy 0 < min < initial fill < max < 1 (initial fill 0.8)"
    ));

    let mut v = base();
    v["nodes"][1]["pressure"] = json!(4.7e6);
    assert!(has(
        &issues(v),
        "Tank run: liquid and ullage must start at the same pressure"
    ));

    let mut v = base();
    v["tanks"][0]
        .as_object_mut()
        .unwrap()
        .remove("acceleration");
    assert!(has(
        &issues(v.clone()),
        "Tank run needs an acceleration [m/s²] along its axis or an accelerationSchedule"
    ));
    v["tanks"][0]["accelerationSchedule"] = json!([[0.0, 9.80665]]);
    assert!(issues(v).is_empty());

    let mut v = base();
    v["species"] = json!({ "names": ["a", "b"], "molecularWeights": [28.0, 32.0] });
    assert!(has(
        &issues(v),
        "Interfaces, tanks and wall compliance do not support species"
    ));
}

/// A table geometry: the surface area and the level are interpolated in
/// the fill fraction.
#[test]
fn a_table_geometry_interpolates_the_surface_area() {
    let mut v = tank(0.1, 0.5, 0.8, 0.3, 0.0, 100.0);
    v["tanks"][0]["geometry"] =
        json!({ "shape": "table", "points": [[0.0, 0.0, 0.0], [0.5, 0.04, 0.1], [1.0, 0.0, 0.3]] });
    let r = transient_json(v);
    assert!(r.converged);
    let t = tank_of(&r, "run");
    for k in 0..r.times.len() {
        let f = t.fill_fraction[k];
        let expected = 0.04 * (1.0 - f) / 0.5;
        assert!(
            (t.interface_area[k] / expected - 1.0).abs() < 1e-12,
            "sample {k}"
        );
        let level = 0.1 + 0.2 * (f - 0.5) / 0.5;
        assert!((t.level[k] / level - 1.0).abs() < 1e-12, "sample {k}");
    }
}

/// Sphere: the reported level z solves V_L = π z² (3R − z)/3 and the area
/// is π z (D − z) (the cap and its base circle), both to 1e-12 relative.
#[test]
fn a_sphere_reports_the_cap_level_and_area() {
    let r = transient_json(tank(0.1, 0.5, 0.8, 0.3, 0.0, 100.0));
    let t = tank_of(&r, "run");
    let d = openflume_core::math::cbrt(6.0 * V_TANK / std::f64::consts::PI);
    for k in 0..r.times.len() {
        let z = t.level[k];
        let v = std::f64::consts::PI * z * z * (1.5 * d - z) / 3.0;
        assert!(
            (v / (t.fill_fraction[k] * V_TANK) - 1.0).abs() < 1e-12,
            "sample {k}"
        );
        let a = std::f64::consts::PI * z * (d - z);
        assert!((t.interface_area[k] / a - 1.0).abs() < 1e-12, "sample {k}");
    }
}

/// The level and surface of the analytic shapes against their closed-form
/// volumes, to 1e-12 relative: for each the solver's level z at every
/// sample gives back the liquid volume, V(z) = fill·V, and the surface area
/// is the section A(z) at that level.
///
/// * Spheroid of equatorial radius a and half-height c = 3V/(4πa²):
///   V(z) = π a² (c z² − z³/3)/c², A(z) = π a² z (2c − z)/c².
/// * Vertical cylinder of radius r with 2:1 ellipsoidal heads of height
///   e = r/2 and straight length L = (V − 4πr²e/3)/(πr²), at fills on the
///   straight section and in the bottom head (fill 0.03):
///   V(z) = πr²(e z² − z³/3)/e² in the head, 2πr²e/3 + πr²(z − e) above.
#[test]
fn spheroid_and_ellipsoidal_head_levels_hold_the_liquid_volume() {
    let pi = std::f64::consts::PI;
    for fill in [0.8, 0.5] {
        let mut v = tank(0.1, 0.3, fill, 0.3, 0.0, 100.0);
        v["tanks"][0]["geometry"] = json!({ "shape": "spheroid", "diameter": 0.25 });
        let r = transient_json(v);
        assert!(r.converged);
        let t = tank_of(&r, "run");
        let a: f64 = 0.125;
        let c = 3.0 * V_TANK / (4.0 * pi * a * a);
        for k in 0..r.times.len() {
            let z = t.level[k];
            let vol = pi * a * a * (c * z * z - z * z * z / 3.0) / (c * c);
            assert!((vol / (t.fill_fraction[k] * V_TANK) - 1.0).abs() < 1e-12);
            let area = pi * a * a * z * (2.0 * c - z) / (c * c);
            assert!((t.interface_area[k] / area - 1.0).abs() < 1e-12);
        }
    }
    let (rad, e): (f64, f64) = (0.08, 0.04);
    for fill in [0.8, 0.05] {
        let mut v = tank(0.1, 0.3, fill, 0.03, 0.0, 100.0);
        v["tanks"][0]["fillLimits"] = json!([0.01, 0.98]);
        v["tanks"][0]["geometry"] = json!({ "shape": "verticalCylinder", "diameter": 2.0 * rad,
            "heads": "ellipsoidal", "headHeight": e });
        let r = transient_json(v);
        assert!(r.converged);
        let t = tank_of(&r, "run");
        let full = pi * rad * rad;
        for k in 0..r.times.len() {
            let z = t.level[k];
            let (vol, area) = if z < e {
                (
                    full * (e * z * z - z * z * z / 3.0) / (e * e),
                    full * z * (2.0 * e - z) / (e * e),
                )
            } else {
                (2.0 / 3.0 * full * e + full * (z - e), full)
            };
            assert!(
                (vol / (t.fill_fraction[k] * V_TANK) - 1.0).abs() < 1e-12,
                "fill {fill}"
            );
            assert!(
                (t.interface_area[k] / area - 1.0).abs() < 1e-12,
                "fill {fill}"
            );
            assert_eq!(z < e, fill < 0.5);
        }
    }
}

/// Liquid head and flight acceleration: a tank drained through a
/// `resistance` (K = 1, A = 8.66e-6 m²) into a 40 bar sink, its
/// acceleration ramped from 1 g to 30 m/s² over 0.5 s.  At every sample the
/// tank reports the scheduled acceleration and the head ρ_L·a·z, and the
/// branch closes its momentum row with the bottom pressure: P_L + head −
/// P_sink = K ṁ|ṁ|/(2 ρ_L A²) (manual §4.3.4), to 1e-9 relative.
#[test]
fn the_outlet_sees_the_liquid_head_at_the_scheduled_acceleration() {
    let area = 8.66e-6;
    let mut v = tank(0.05, 1.0, 0.8, 0.3, 0.0, 100.0);
    v["nodes"][2]["pressure"] = json!(4.0e6);
    v["tanks"][0]["accelerationSchedule"] = json!([[0.0, 9.80665], [0.5, 30.0]]);
    v["branches"][0]["component"] = json!({ "type": "resistance", "k": 1.0, "area": area });
    let r = transient_json(v);
    assert!(r.converged);
    let t = tank_of(&r, "run");
    let (liq, out) = (&r.nodes["liq"], &r.branches["out"]);
    for k in 0..r.times.len() {
        let time = r.times[k];
        let a = if time < 0.5 {
            9.80665 + (30.0 - 9.80665) * time / 0.5
        } else {
            30.0
        };
        assert!((t.acceleration[k] / a - 1.0).abs() < 1e-12, "sample {k}");
        let head = liq.density[k] * a * t.level[k];
        assert!((t.liquid_head[k] / head - 1.0).abs() < 1e-12, "sample {k}");
        if k == 0 {
            continue;
        }
        let m = out.mdot[k];
        let drop = m * m.abs() / (2.0 * liq.density[k] * area * area);
        let lhs = liq.pressure[k] + t.liquid_head[k] - 4.0e6;
        assert!(
            (lhs / drop - 1.0).abs() < 1e-9,
            "sample {k}: {lhs} vs {drop} Pa"
        );
    }
    assert!(t.liquid_head[r.times.len() - 1] > 2.0 * t.liquid_head[0]);
}

/// A closed tank (5 L sphere of N₂O at 48 bar, half full; its outlet a
/// zero flow source) with one wall
/// band over its upper half, z ∈ [D/2, D], a 0.5 kg wall at cp 500
/// J/(kg·K) and 10 K below the surface, and no surface heat transfer.
/// The band is dry (w = 0), so its liquid conductor carries nothing and
/// its ullage conductor gives way to the condensing film (h_c = 200
/// W/(m²·K)) while the wall is below T_s.
fn banded(dt: f64, end: f64, condensation: Option<f64>) -> Value {
    let pi = std::f64::consts::PI;
    let d = openflume_core::math::cbrt(6.0 * V_TANK / pi);
    let area = pi * d * (d / 2.0);
    let f = n2o();
    let t_s = f.saturation(4.8e6).unwrap().tsat;
    let mut band = json!({ "solid": "wall", "z": [d / 2.0, d], "liquidConductor": "wl",
        "ullageConductor": "wv" });
    if let Some(h) = condensation {
        band["condensation"] = json!({ "h": h });
    }
    let mut doc = tank(dt, end, 0.5, 0.0, 0.0, 0.0);
    doc["tanks"][0]["wallBands"] = json!([band]);
    doc["solidNodes"] = json!([{ "id": "wall", "type": "solid", "x": 0, "y": 0,
        "temperature": t_s - 10.0, "mass": 0.5, "cp": 500.0 }]);
    doc["conductors"] = json!([
        { "id": "wl", "from": "wall", "to": "liq", "type": { "kind": "convection", "h": 50.0, "area": area } },
        { "id": "wv", "from": "wall", "to": "ull", "type": { "kind": "convection", "h": 20.0, "area": area } }
    ]);
    doc
}

/// Wall condensation: on the dry, cold band of [`banded`] the film takes
/// q_c = h_c·A_dry·(T_s − T_w) into the wall and the vapor gives it
/// q_s = h_v·A_dry·(T_U − T_s); ṁ_c = (q_c − q_s)/h_fg condenses into the
/// liquid.  Per step the tank's mass is constant to 1e-12, the reported
/// film heat is h_c·A·(T_s − T_w) at the published state (1e-9), the
/// condensate falls with the wall's approach to T_s, the dry band's liquid
/// conductor carries no heat and its ullage conductor none while the film
/// is on, and fluid plus wall energy close to 1e-8 of the film heat
/// (measured 1.1e-9; the wall is solved in its own subsystem against the
/// published fluid state, so the pair closes to the outer-iteration
/// tolerance, not to the Newton tolerance).
#[test]
fn a_cold_dry_wall_band_condenses_ullage_vapor() {
    let dt = 0.05;
    let r = transient_json(banded(dt, 1.0, Some(200.0)));
    assert!(r.converged);
    let t = tank_of(&r, "run");
    let wall = &r.solid_nodes.as_ref().unwrap()["wall"].temperature;
    let conductors = r.conductors.as_ref().unwrap();
    let pi = std::f64::consts::PI;
    let d = openflume_core::math::cbrt(6.0 * V_TANK / pi);
    let area = pi * d * (d / 2.0);
    let (m0, _) = inventory(&r, 0);
    for k in 1..r.times.len() {
        let (m1, u1) = inventory(&r, k);
        let (_, u0) = inventory(&r, k - 1);
        assert!((m1 / m0 - 1.0).abs() < 1e-12, "sample {k}");
        let q = 200.0 * area * (t.surface_temperature[k] - wall[k]);
        assert!((t.wall_film_heat[k] / q - 1.0).abs() < 1e-9, "sample {k}");
        assert!(t.wall_condensation_rate[k] > 0.0, "sample {k}");
        assert_eq!(conductors["wl"].heat_rate[k], 0.0);
        assert_eq!(conductors["wv"].heat_rate[k], 0.0);
        let du = (u1 - u0) / dt + 0.5 * 500.0 * (wall[k] - wall[k - 1]) / dt;
        assert!(
            du.abs() < 1e-8 * q,
            "energy, sample {k}: {du:e} W of {q:e} W"
        );
    }
    let c = &t.wall_condensation_rate;
    assert!(c.windows(2).skip(1).all(|w| w[1] < w[0]), "{c:?}");
}

/// Without a film law the dry band exchanges heat with the ullage through
/// its ullage conductor at the dry fraction, h·(1 − w)·A·(T_w − T_U), and
/// nothing condenses on the wall.
#[test]
fn a_dry_band_without_a_film_law_convects_to_the_ullage() {
    let r = transient_json(banded(0.05, 0.5, None));
    assert!(r.converged);
    let t = tank_of(&r, "run");
    let wall = &r.solid_nodes.as_ref().unwrap()["wall"].temperature;
    let wv = &r.conductors.as_ref().unwrap()["wv"].heat_rate;
    let pi = std::f64::consts::PI;
    let d = openflume_core::math::cbrt(6.0 * V_TANK / pi);
    let area = pi * d * (d / 2.0);
    for k in 1..r.times.len() {
        assert_eq!(t.wall_condensation_rate[k], 0.0);
        let q = 20.0 * area * (wall[k] - r.nodes["ull"].temperature[k]);
        assert!(
            (wv[k] / q - 1.0).abs() < 1e-9,
            "sample {k}: {} vs {q}",
            wv[k]
        );
    }
}

/// A band spanning the whole sphere, half wetted: its conductors carry
/// h·w·A·(T_w − T_L) to the liquid and h·(1 − w)·A·(T_w − T_U) to the
/// ullage, with w = z/D the wetted height fraction at the reported level,
/// which for a sphere zone is also the wetted area fraction (Archimedes'
/// hat-box theorem).  To 1e-9 per sample.
#[test]
fn a_partly_wetted_band_splits_its_conductance_by_the_wetted_fraction() {
    let pi = std::f64::consts::PI;
    let d = openflume_core::math::cbrt(6.0 * V_TANK / pi);
    let area = pi * d * d;
    let t_s = n2o().saturation(4.8e6).unwrap().tsat;
    let mut doc = banded(0.05, 0.5, None);
    doc["tanks"][0]["wallBands"][0]["z"] = json!([0.0, d]);
    doc["solidNodes"][0]["temperature"] = json!(t_s + 10.0);
    doc["conductors"][0]["type"]["area"] = json!(area);
    doc["conductors"][1]["type"]["area"] = json!(area);
    let r = transient_json(doc);
    assert!(r.converged);
    let t = tank_of(&r, "run");
    let wall = &r.solid_nodes.as_ref().unwrap()["wall"].temperature;
    let c = r.conductors.as_ref().unwrap();
    for k in 1..r.times.len() {
        let w = t.level[k] / d;
        assert!(w > 0.45 && w < 0.55, "sample {k}: w = {w}");
        let ql = 50.0 * w * area * (wall[k] - r.nodes["liq"].temperature[k]);
        let qv = 20.0 * (1.0 - w) * area * (wall[k] - r.nodes["ull"].temperature[k]);
        assert!(
            (c["wl"].heat_rate[k] / ql - 1.0).abs() < 1e-9,
            "sample {k}: {} vs {ql}",
            c["wl"].heat_rate[k]
        );
        assert!(
            (c["wv"].heat_rate[k] / qv - 1.0).abs() < 1e-9,
            "sample {k}: {} vs {qv}",
            c["wv"].heat_rate[k]
        );
    }
}

/// The two-zone N₂O feed example drains with both zones saturated: the
/// liquid flashes and the expanding ullage condenses, so separation and
/// rain-out hold each zone on its saturation line and the surface carries
/// no heat at any coefficient.  Its h = 0 and h = 1e5 W/(m²·K) runs, the
/// zero-exchange and equilibrium bounds, give the same ullage pressure to
/// 1e-9 relative over the drain and the blowdown after depletion.
#[test]
fn the_two_zone_feed_example_is_independent_of_the_surface_coefficient() {
    use openflume_core::schema::SurfaceHeatTransfer;
    let base = support::models::example("n2o-self-pressurizing-feed-two-zone-tank");
    let mut stiff = base.clone();
    let tank = &mut stiff.tanks.as_mut().unwrap()[0];
    tank.interface.liquid_side = SurfaceHeatTransfer::Constant { h: 1e5 };
    tank.interface.vapor_side = SurfaceHeatTransfer::Constant { h: 1e5 };
    let a = support::solve::transient(&base);
    let b = support::solve::transient(&stiff);
    assert!(a.converged && b.converged);
    assert!(tank_of(&a, "runTank").liquid_depleted.last() == Some(&true));
    let (pa, pb) = (
        &a.nodes["runUllage"].pressure,
        &b.nodes["runUllage"].pressure,
    );
    for (k, (x, y)) in pa.iter().zip(pb).enumerate() {
        assert!((x / y - 1.0).abs() < 1e-9, "sample {k}: {x} vs {y}");
    }
    assert!(
        tank_of(&b, "runTank")
            .q_vapor_side
            .iter()
            .all(|q| q.abs() < 1e-6)
    );
}

/// A steady solve of a transient model with a tank (the command line's
/// `--mode steady`) is refused with the validation issue of a steady tank,
/// since validation follows `settings.mode`.
#[test]
fn a_steady_solve_of_a_tank_model_is_refused() {
    use openflume_core::solver::{SolverError, solve_steady};
    use openflume_core::validate::ValidationIssue;
    let c = cfg(tank(0.1, 1.0, 0.8, 0.3, 0.0, 100.0));
    match solve_steady(&c, Default::default()) {
        Err(SolverError::InvalidModel { issues }) => assert!(matches!(
            issues.as_slice(),
            [ValidationIssue::TankNeedsTransient { id }] if id.as_str() == "run"
        )),
        other => panic!("{:?}", other.map(|r| r.converged)),
    }
}

/// The two-zone feed example converges at every step on both backends and
/// at dt = 0.1 and 0.2 s, through the step on which the liquid reaches its
/// lower limit and the ingestion flow opens (10.4 s).  That step needs the
/// outlet blend's derivative in ṁ_g at ṁ_g = 0: without it the ingestion
/// and separation columns are opposite in every row and the step does not
/// converge.
#[test]
fn the_two_zone_feed_example_converges_through_depletion_on_both_backends() {
    let base = serde_json::to_value(support::models::example(
        "n2o-self-pressurizing-feed-two-zone-tank",
    ))
    .unwrap();
    for backend in ["tabular", "heos"] {
        for dt in [0.1, 0.2] {
            let mut doc = base.clone();
            doc["fluid"]["params"]["backend"] = json!(backend);
            doc["settings"]["dt"] = json!(dt);
            let r = transient_json(doc);
            let steps = r.step_converged.as_ref().unwrap();
            let bad: Vec<usize> = (0..steps.len()).filter(|&k| !steps[k]).collect();
            assert!(
                r.converged && bad.is_empty(),
                "{backend}, dt {dt}: steps {bad:?}"
            );
            assert!(tank_of(&r, "runTank").liquid_depleted.last() == Some(&true));
        }
    }
}
