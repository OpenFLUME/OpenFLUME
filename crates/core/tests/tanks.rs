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

use openflume_core::fluids::{FluidModel, RealFluid};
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
                             "vaporSide": { "law": "constant", "h": h } } }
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
        eprintln!("h {h}: {e:?} {rich:e}");
        for w in e.windows(2) {
            assert!((w[0] / w[1] - 2.0).abs() < 0.02, "first order: {e:?}");
        }
        assert!(rich.abs() < 1e-6, "Richardson {rich:e}");
    }
}
