//! Heated pipe along a path through the saturation dome: the exact
//! integral of `ṁ dh/dx = (UA/L)(T_wall − T(h))` at constant pressure with
//! `T` linear in `h` in each single-phase region and `T = T_sat` in the
//! dome (`components::heated_pipe::path_heat`).  Every fluid is HEOS
//! nitrogen at 2 bar unless a case says otherwise.

mod support;

use std::sync::Arc;

use openflume_core::closure_params::ResolvedClosureParams;
use openflume_core::components::heated_pipe::{
    DomeEdges, PathInlet, PathRegion, miropolskii_pipe_h_stub, path_heat,
};
use openflume_core::components::{BranchComponent, HeatedPipe, SharedFluid};
use openflume_core::dual::{self, Dual};
use openflume_core::fluids::{
    DaltonMixture, FluidModel, FluidModelExt, FluidPhase, FluidResult, RealFluid, SatProps,
};
use openflume_core::math::DetMath;
use openflume_core::scalar::Scalar;
use openflume_core::schema::SteadyResult;
use serde_json::{Value, json};
use support::solve::{cfg, steady};

const P: f64 = 2e5;
const UA: f64 = 2.0;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

fn n2() -> SharedFluid {
    Arc::new(RealFluid::new("Nitrogen").unwrap())
}

fn sat(f: &SharedFluid) -> SatProps {
    f.saturation(P).unwrap()
}

fn pipe_with(ua: f64, t_wall: f64) -> HeatedPipe {
    HeatedPipe::new(
        1.0,
        0.01,
        1e-6,
        0.0,
        ua,
        t_wall,
        None,
        None,
        miropolskii_pipe_h_stub,
    )
}

/// The heat at the inlet `(P, h)` as the solver hands it to the pipe: the
/// inlet temperature and c_p from `state_ph` (c_p 0 in the dome).
fn heat_at(hp: &HeatedPipe, f: &SharedFluid, mdot: f64, h: f64) -> f64 {
    let ph = f.state_ph(P, h).unwrap();
    hp.branch_heat(mdot, ph.t, ph.cp.unwrap_or(0.0), Some(f), Some(P), Some(h))
        .unwrap()
}

/// The whole-pipe ε-NTU law, `ṁ c_p (1 − e^{−UA/(ṁ c_p)}) (T_w − T)`,
/// operation for operation.
fn eps_ntu(mdot: f64, ua: f64, t_wall: f64, t: f64, cp: f64) -> f64 {
    let ntu = ua / (mdot * cp);
    let epsilon = 1.0 - (-ntu).dexp();
    mdot * cp * epsilon * (t_wall - t)
}

/// The single-phase piece over the length fraction `r`, from `(t0, cp0)`.
fn piece(mdot: f64, ua: f64, t_wall: f64, t0: f64, cp0: f64, r: f64) -> f64 {
    mdot * cp0 * (1.0 - (-(ua * r) / (mdot * cp0)).dexp()) * (t_wall - t0)
}

/// RK4 of `dh/dξ = (UA/ṁ)(T_w − T(h))` over ξ ∈ [0, 1] with the piecewise
/// `T(h)` of the law; returns `ṁ (h(1) − h_in)`.  An independent check of
/// the closed form: it knows nothing of the edge crossings.
fn rk4(mdot: f64, ua: f64, t_wall: f64, inlet: PathInlet<f64>, s: &SatProps, n: usize) -> f64 {
    let t_of = |h: f64| -> f64 {
        if h < s.hf {
            if inlet.region == PathRegion::Liquid {
                inlet.t + (h - inlet.h) / inlet.cp
            } else {
                s.tsat + (h - s.hf) / s.cpf
            }
        } else if h > s.hg {
            if inlet.region == PathRegion::Vapor {
                inlet.t + (h - inlet.h) / inlet.cp
            } else {
                s.tsat + (h - s.hg) / s.cpg
            }
        } else {
            s.tsat
        }
    };
    let f = |h: f64| ua / mdot * (t_wall - t_of(h));
    let dx = 1.0 / n as f64;
    let mut h = inlet.h;
    for _ in 0..n {
        let k1 = f(h);
        let k2 = f(h + 0.5 * dx * k1);
        let k3 = f(h + 0.5 * dx * k2);
        let k4 = f(h + dx * k3);
        h += dx / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
    }
    mdot * (h - inlet.h)
}

fn inlet_at(f: &SharedFluid, h: f64) -> PathInlet<f64> {
    let ph = f.state_ph(P, h).unwrap();
    let region = match ph.phase {
        FluidPhase::TwoPhase => PathRegion::Dome,
        FluidPhase::Liquid => PathRegion::Liquid,
        _ => PathRegion::Vapor,
    };
    PathInlet {
        region,
        h,
        t: ph.t,
        cp: ph.cp.unwrap_or(0.0),
    }
}

// ---- closed form in each region -------------------------------------------

#[test]
fn a_dome_inlet_that_stays_in_the_dome_takes_ua_times_the_wall_difference() {
    // Reference: T = T_sat along the whole pipe, Q = UA (T_w − T_sat) when
    // UA (T_w − T_sat) < ṁ (h_g − h_in).  10 g/s at quality 0.5, wall 120 K:
    // 73 W against 995 W to dry out.  1e-14 relative (one rounding).
    let f = n2();
    let s = sat(&f);
    let h = f.enthalpy_pq(P, 0.5).unwrap();
    let q = heat_at(&pipe_with(UA, 120.0), &f, 0.01, h);
    assert!(rel(q, UA * (120.0 - s.tsat)) < 1e-14, "{q}");
    // Condensing: wall 70 K.
    let q = heat_at(&pipe_with(UA, 70.0), &f, 0.01, h);
    assert!(rel(q, UA * (70.0 - s.tsat)) < 1e-14, "{q}");
}

#[test]
fn a_dome_inlet_that_dries_out_continues_as_vapor_from_the_saturated_vapor_state() {
    // 0.2 g/s at quality 0.5, wall 120 K: the dome takes
    // ṁ (h_g − h_in) ≈ 20 W of the 73 W UA·ΔT over the first 27 % of the
    // length; the rest heats vapor from (h_g, T_sat) at c_p,g.
    let f = n2();
    let s = sat(&f);
    let (mdot, t_w) = (2e-4, 120.0);
    let h = f.enthalpy_pq(P, 0.5).unwrap();
    let q = heat_at(&pipe_with(UA, t_w), &f, mdot, h);
    // Reference: closed form per region, written out here.  1e-13 relative.
    let q_dome = mdot * (s.hg - h);
    let r_dome = q_dome / (UA * (t_w - s.tsat));
    assert!(r_dome > 0.2 && r_dome < 0.3, "{r_dome}");
    let q_ref = q_dome + piece(mdot, UA, t_w, s.tsat, s.cpg, 1.0 - r_dome);
    assert!(rel(q, q_ref) < 1e-13, "{q} vs {q_ref}");
    // Reference: RK4 of the ODE at 2e5 steps.  1e-7 relative: first-order
    // error of the one step that holds the kink at h_g.
    let q_rk = rk4(mdot, UA, t_w, inlet_at(&f, h), &s, 200_000);
    assert!(rel(q, q_rk) < 1e-7, "{q} vs RK4 {q_rk}");
}

#[test]
fn a_subcooled_inlet_enters_the_dome_where_its_enthalpy_reaches_the_saturated_liquid() {
    // 2 g/s of liquid at 75 K (T_sat 83.6 K), wall 120 K.
    let f = n2();
    let s = sat(&f);
    let (mdot, t_w) = (2e-3, 120.0);
    let h = f.enthalpy(P, 75.0).unwrap();
    let inlet = inlet_at(&f, h);
    assert_eq!(inlet.region, PathRegion::Liquid);
    let q = heat_at(&pipe_with(UA, t_w), &f, mdot, h);
    // Reference: T linear in h at the inlet slope reaches h_f at
    // ξ₁ = ln((T_w − T_in)/(T_w − T_in − (h_f − h_in)/c_p))·ṁ c_p/UA; the
    // dome then takes UA (T_w − T_sat)(1 − ξ₁).  1e-13 relative.
    let dt0 = t_w - inlet.t;
    let dte = dt0 - (s.hf - h) / inlet.cp;
    let xi1 = (dt0 / dte).dln() * mdot * inlet.cp / UA;
    assert!(xi1 > 0.05 && xi1 < 0.95, "{xi1}");
    let q_ref = mdot * (s.hf - h) + UA * (t_w - s.tsat) * (1.0 - xi1);
    assert!(rel(q, q_ref) < 1e-13, "{q} vs {q_ref}");
    let q_rk = rk4(mdot, UA, t_w, inlet, &s, 200_000);
    assert!(rel(q, q_rk) < 1e-7, "{q} vs RK4 {q_rk}");
}

#[test]
fn a_subcooled_inlet_can_cross_the_whole_dome_into_vapor() {
    // 0.1 g/s of liquid at 75 K, UA 20 W/K, wall 120 K: three regions.
    let f = n2();
    let s = sat(&f);
    let (mdot, ua, t_w) = (1e-4, 20.0, 120.0);
    let h = f.enthalpy(P, 75.0).unwrap();
    let inlet = inlet_at(&f, h);
    let q = heat_at(&pipe_with(ua, t_w), &f, mdot, h);
    // Reference: liquid to h_f, the dome at constant dh/dx to h_g, vapor
    // from (h_g, T_sat) at c_p,g over what is left.  1e-13 relative.
    let dt0 = t_w - inlet.t;
    let xi1 = (dt0 / (dt0 - (s.hf - h) / inlet.cp)).dln() * mdot * inlet.cp / ua;
    let xi2 = mdot * (s.hg - s.hf) / (ua * (t_w - s.tsat));
    assert!(xi1 + xi2 < 0.9, "{xi1} {xi2}");
    let q_ref = mdot * (s.hg - h) + piece(mdot, ua, t_w, s.tsat, s.cpg, 1.0 - xi1 - xi2);
    assert!(rel(q, q_ref) < 1e-13, "{q} vs {q_ref}");
    let q_rk = rk4(mdot, ua, t_w, inlet, &s, 200_000);
    assert!(rel(q, q_rk) < 1e-7, "{q} vs RK4 {q_rk}");
}

#[test]
fn a_vapor_cooled_below_saturation_condenses_through_the_dome_into_liquid() {
    // 0.1 g/s of vapor at 100 K, UA 20 W/K, wall 70 K.
    let f = n2();
    let s = sat(&f);
    let (mdot, ua, t_w) = (1e-4, 20.0, 70.0);
    let h = f.enthalpy(P, 100.0).unwrap();
    let inlet = inlet_at(&f, h);
    assert_eq!(inlet.region, PathRegion::Vapor);
    let q = heat_at(&pipe_with(ua, t_w), &f, mdot, h);
    // Reference: the mirror of the boiling path, 1e-13 relative.
    let dt0 = t_w - inlet.t;
    let xi1 = (dt0 / (dt0 - (s.hg - h) / inlet.cp)).dln() * mdot * inlet.cp / ua;
    let xi2 = mdot * (s.hf - s.hg) / (ua * (t_w - s.tsat));
    assert!(xi1 + xi2 < 0.9, "{xi1} {xi2}");
    let q_ref = mdot * (s.hf - h) + piece(mdot, ua, t_w, s.tsat, s.cpf, 1.0 - xi1 - xi2);
    assert!(rel(q, q_ref) < 1e-13, "{q} vs {q_ref}");
    assert!(q < mdot * (s.hf - h), "the outlet is subcooled");
    let q_rk = rk4(mdot, ua, t_w, inlet, &s, 200_000);
    assert!(rel(q, q_rk) < 1e-7, "{q} vs RK4 {q_rk}");
}

#[test]
fn a_liquid_whose_line_reaches_the_edge_below_a_wall_colder_than_saturation_stays_on_the_edge() {
    // Synthetic edges: the inlet line T = 80 K + h/(2000 J/(kg·K)) from
    // h = 0 reaches h_f = 10 kJ/kg at 85 K, below a wall at 87 K, and
    // T_sat = 90 K is above the wall, so the dome would cool the stream back
    // across h_f: the state stays at h_f.  UA/(ṁ c_p) = 5 takes it there at
    // ξ = ln(7/2)/5 = 0.25.  Reference: Q = ṁ (h_f − h_in) = 10 W, 1e-15
    // relative.  Real liquid nitrogen at 2 bar has its line above T_sat at
    // h_f (c_p rises toward saturation), so a real fluid seldom shows it.
    let inlet = PathInlet {
        region: PathRegion::Liquid,
        h: 0.0,
        t: 80.0,
        cp: 2000.0,
    };
    let e = DomeEdges {
        t_sat: 90.0,
        t_dew: 90.0,
        h_f: 1e4,
        h_g: 2e5,
        cp_f: 2100.0,
        cp_g: 1100.0,
    };
    let q = path_heat(1e-3, 10.0, 10.0, 87.0, inlet, Some(&e));
    assert!(rel(q, 10.0) < 1e-15, "{q}");
    // A wall above T_sat continues into the dome: 10 W plus
    // UA (T_w − T_sat)(1 − 0.25) = 15 W.
    let q = path_heat(1e-3, 10.0, 10.0, 92.0, inlet, Some(&e));
    let xi = (12.0f64 / 7.0).dln() / 5.0;
    assert!(rel(q, 10.0 + 10.0 * 2.0 * (1.0 - xi)) < 1e-14, "{q}");
}

#[test]
fn a_miropolskii_dome_inlet_takes_the_correlation_over_the_dome_and_ua_in_the_vapor() {
    // A stand-in correlation, h = 300 W/(m²·K) on πDL = 0.0314 m²
    // (9.4 W/K against UA = 2 W/K), as the registry passes the Miropolskii
    // function.
    fn h_const(
        _: f64,
        _: f64,
        _: &dyn FluidModel,
        _: f64,
        _: f64,
        _: &ResolvedClosureParams,
    ) -> FluidResult<f64> {
        Ok(300.0)
    }
    let f = n2();
    let s = sat(&f);
    let (mdot, t_w) = (5e-4, 120.0);
    let hp = HeatedPipe::new(
        1.0,
        0.01,
        1e-6,
        0.0,
        UA,
        t_w,
        Some(openflume_core::schema::BoilingModel::Miropolskii),
        None,
        h_const,
    );
    let ua_dome = 300.0 * std::f64::consts::PI * 0.01 * 1.0;
    let h = f.enthalpy_pq(P, 0.5).unwrap();
    let q = heat_at(&hp, &f, mdot, h);
    // Reference: the dome at h·πDL to h_g, then vapor at UA.  1e-13.
    let q_dome = mdot * (s.hg - h);
    let r_dome = q_dome / (ua_dome * (t_w - s.tsat));
    assert!(r_dome < 0.5, "{r_dome}");
    let q_ref = q_dome + piece(mdot, UA, t_w, s.tsat, s.cpg, 1.0 - r_dome);
    assert!(rel(q, q_ref) < 1e-13, "{q} vs {q_ref}");
    // Staying in the dome: h·πDL (T_w − T_sat), bit for bit.
    let q = heat_at(&hp, &f, 0.05, h);
    assert_eq!(
        q,
        300.0 * (std::f64::consts::PI * 0.01 * 1.0) * (t_w - s.tsat)
    );
}

// ---- unchanged single-phase results ----------------------------------------

#[test]
fn a_path_that_stays_in_one_single_phase_region_reproduces_the_eps_ntu_law_bit_for_bit() {
    let f = n2();
    let s = sat(&f);
    let check = |f: &SharedFluid, p: f64, h: f64, mdot: f64, ua: f64, t_w: f64| {
        let ph = f.state_ph(p, h).unwrap();
        let cp = ph.cp.unwrap();
        let hp = pipe_with(ua, t_w);
        let q = hp
            .branch_heat(mdot, ph.t, cp, Some(f), Some(p), Some(h))
            .unwrap();
        assert_eq!(
            q.to_bits(),
            eps_ntu(mdot, ua, t_w, ph.t, cp).to_bits(),
            "p {p} h {h} ṁ {mdot} UA {ua} T_w {t_w}"
        );
        // Reverse flow takes |ṁ|.
        let q = hp
            .branch_heat(-mdot, ph.t, cp, Some(f), Some(p), Some(h))
            .unwrap();
        assert_eq!(q.to_bits(), eps_ntu(mdot, ua, t_w, ph.t, cp).to_bits());
    };
    let liquid = f.enthalpy(P, 75.0).unwrap();
    let vapor = f.enthalpy(P, 150.0).unwrap();
    // Liquid cooled; vapor heated: they move away from the dome.
    check(&f, P, liquid, 0.01, UA, 65.0);
    check(&f, P, vapor, 0.01, UA, 300.0);
    // Liquid heated, vapor cooled, short of the edge (the inlet line meets
    // T_w, or the pipe ends, first).
    check(&f, P, liquid, 0.01, UA, 80.0);
    check(&f, P, liquid, 1.0, UA, 120.0);
    check(&f, P, vapor, 1.0, UA, 70.0);
    check(&f, P, vapor, 0.01, UA, 100.0);
    // Supercritical pressure: no dome.
    check(&f, 5e6, f.enthalpy(5e6, 100.0).unwrap(), 1e-4, UA, 200.0);
    // The two short-of-edge cases above really stay short of it.
    let ph = f.state_ph(P, liquid).unwrap();
    let q = eps_ntu(1.0, UA, 120.0, ph.t, ph.cp.unwrap());
    assert!(liquid + q / 1.0 < s.hf);
    // The single-phase path without a fluid (legacy rows, analytic fluids).
    let hp = pipe_with(50.0, 350.0);
    let q = hp
        .branch_heat(0.4, 300.0, 4182.0, None, None, None)
        .unwrap();
    assert_eq!(
        q.to_bits(),
        eps_ntu(0.4, 50.0, 350.0, 300.0, 4182.0).to_bits()
    );
}

// ---- continuity across the dome edges --------------------------------------

#[test]
fn the_heat_is_continuous_as_the_inlet_crosses_each_dome_edge() {
    // Inlets at h_edge ± 1e-3 J/kg on HEOS nitrogen.  Reference: the
    // continuity of the law; the two sides differ by the inlet change
    // ṁ·2e-3 J/kg and by HEOS's T and c_p across 2e-3 J/kg of enthalpy.
    // Bar 1e-7 relative of Q.
    let f = n2();
    let s = sat(&f);
    let d = 1e-3;
    for (edge, h_edge, t_w) in [
        ("h_f, boiling", s.hf, 120.0),
        ("h_g, boiling", s.hg, 120.0),
        ("h_f, condensing", s.hf, 70.0),
        ("h_g, condensing", s.hg, 70.0),
    ] {
        for mdot in [1e-4, 1e-3, 1e-2] {
            let hp = pipe_with(UA, t_w);
            let below = heat_at(&hp, &f, mdot, h_edge - d);
            let above = heat_at(&hp, &f, mdot, h_edge + d);
            assert!(
                rel(below, above) < 1e-7,
                "{edge}, ṁ {mdot}: {below} vs {above}"
            );
        }
    }
}

#[test]
fn the_heat_is_continuous_in_the_flow_where_the_outlet_reaches_a_dome_edge() {
    // A dome inlet at quality 0.5 dries out at the pipe end when
    // ṁ* (h_g − h_in) = UA (T_w − T_sat).  Reference: on both sides of ṁ*
    // the heat tends to UA (T_w − T_sat); 1e-9 relative at ṁ*·(1 ± 1e-9).
    let f = n2();
    let s = sat(&f);
    let t_w = 120.0;
    let h = f.enthalpy_pq(P, 0.5).unwrap();
    let q_star = UA * (t_w - s.tsat);
    let m_star = q_star / (s.hg - h);
    let hp = pipe_with(UA, t_w);
    for m in [m_star * (1.0 - 1e-9), m_star * (1.0 + 1e-9)] {
        let q = heat_at(&hp, &f, m, h);
        assert!(rel(q, q_star) < 1e-9, "ṁ {m}: {q} vs {q_star}");
    }
}

// ---- Q → 0 with ṁ ----------------------------------------------------------

#[test]
fn the_heat_from_a_dome_inlet_vanishes_with_the_flow() {
    // Quality 0.5, wall 120 K, UA 2 W/K.  Reference: as ṁ → 0 the stream
    // leaves the dome within ṁ (h_g − h_in)/(UA ΔT) of the length and
    // approaches T_w along the vapor line from (h_g, T_sat), the enthalpy
    // h_∞ = h_g + c_p,g (T_w − T_sat): Q = ṁ (h_∞ − h_in) once
    // e^{−UA/(ṁ c_p,g)} underflows, 1e-12 relative.
    let f = n2();
    let s = sat(&f);
    let t_w = 120.0;
    let h = f.enthalpy_pq(P, 0.5).unwrap();
    let hp = pipe_with(UA, t_w);
    let h_inf = s.hg + s.cpg * (t_w - s.tsat);
    for mdot in [1e-5, 1e-6, 1e-8, 1e-12] {
        let q = heat_at(&hp, &f, mdot, h);
        let q_ref = mdot * (h_inf - h);
        assert!(rel(q, q_ref) < 1e-12, "ṁ {mdot}: {q} vs {q_ref}");
    }
    assert_eq!(heat_at(&hp, &f, 0.0, h), 0.0);
    // Below the vapor, a condensing dome inlet: h_∞ = h_f + c_p,f ΔT.
    let hp = pipe_with(UA, 70.0);
    let h_inf = s.hf + s.cpf * (70.0 - s.tsat);
    let q = heat_at(&hp, &f, 1e-8, h);
    assert!(rel(q, 1e-8 * (h_inf - h)) < 1e-12, "{q}");
    assert_eq!(heat_at(&hp, &f, 0.0, h), 0.0);
}

// ---- exact derivatives -----------------------------------------------------

/// The law's inputs as one vector: ṁ, UA, UA_dome, T_w, h_in, T_in, c_p,in,
/// T_sat, h_f, h_g, c_p,f, c_p,g.
fn heat_of<S: Scalar>(x: &[S], region: PathRegion) -> S {
    let inlet = PathInlet {
        region,
        h: x[4],
        t: x[5],
        cp: x[6],
    };
    let e = DomeEdges {
        t_sat: x[7],
        t_dew: x[7],
        h_f: x[8],
        h_g: x[9],
        cp_f: x[10],
        cp_g: x[11],
    };
    path_heat(x[0], x[1], x[2], x[3], inlet, Some(&e))
}

/// Forward-mode derivative of every input against the central difference
/// at a step of 1e-6 of the input.  Each case keeps a margin of at
/// least 1e-3 relative to the nearest change of the region sequence
/// (an edge reached exactly at the pipe end, or an inlet on an edge), so
/// both FD points lie in the same piecewise branch.  Reference: the
/// central difference, whose truncation (1e-6)² × the second derivative is
/// below 1e-9 of the slope's scale; bar 1e-6 relative of the larger of the
/// derivative and Q/x.
fn assert_derivatives(name: &str, x: &[f64], region: PathRegion) {
    let q = heat_of(x, region);
    for k in 0..x.len() {
        if x[k] == 0.0 {
            // c_p of a dome inlet: unused.
            let mut xd: Vec<Dual> = x.iter().map(|&v| Dual::from(v)).collect();
            xd[k] = dual::variable(0.0);
            assert_eq!(heat_of(&xd, region).derivative(), 0.0, "{name}: x[{k}]");
            continue;
        }
        let xd: Vec<Dual> = x
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                if i == k {
                    dual::variable(v)
                } else {
                    Dual::from(v)
                }
            })
            .collect();
        let d = heat_of(&xd, region).derivative();
        let step = 1e-6 * x[k].abs();
        let (mut xp, mut xm) = (x.to_vec(), x.to_vec());
        xp[k] += step;
        xm[k] -= step;
        let fd = (heat_of(&xp, region) - heat_of(&xm, region)) / (2.0 * step);
        let scale = d.abs().max(fd.abs()).max(q.abs() / x[k].abs());
        assert!(
            (d - fd).abs() <= 1e-6 * scale,
            "{name}: ∂Q/∂x[{k}] dual {d} vs central {fd}"
        );
    }
}

#[test]
fn the_dual_derivative_of_the_law_matches_central_differences_in_every_region_sequence() {
    let f = n2();
    let s = sat(&f);
    let x = |mdot: f64, ua: f64, t_w: f64, h: f64| -> Vec<f64> {
        let i = inlet_at(&f, h);
        vec![
            mdot, ua, ua, t_w, h, i.t, i.cp, s.tsat, s.hf, s.hg, s.cpf, s.cpg,
        ]
    };
    let h_liq = f.enthalpy(P, 75.0).unwrap();
    let h_vap = f.enthalpy(P, 100.0).unwrap();
    let h_dome = f.enthalpy_pq(P, 0.5).unwrap();
    let cases = [
        ("liquid only", x(1.0, UA, 120.0, h_liq), PathRegion::Liquid),
        (
            "liquid → dome",
            x(5e-3, UA, 120.0, h_liq),
            PathRegion::Liquid,
        ),
        (
            "liquid → dome → vapor",
            x(1e-4, 20.0, 120.0, h_liq),
            PathRegion::Liquid,
        ),
        ("dome only", x(0.01, UA, 120.0, h_dome), PathRegion::Dome),
        ("dome → vapor", x(2e-4, UA, 120.0, h_dome), PathRegion::Dome),
        ("dome → liquid", x(2e-4, UA, 70.0, h_dome), PathRegion::Dome),
        (
            "vapor → dome → liquid",
            x(1e-4, 20.0, 70.0, h_vap),
            PathRegion::Vapor,
        ),
        (
            "liquid held on the edge",
            x(1e-4, UA, s.tsat - 0.5, f.enthalpy(P, 80.0).unwrap()),
            PathRegion::Liquid,
        ),
    ];
    for (name, x, region) in &cases {
        assert_derivatives(name, x, *region);
    }
    // Next to the boundaries: the dome dries out at 99.9 % and 100.1 % of
    // the length, and the liquid reaches h_f at 99.9 % and 100.1 %.
    let q_star = UA * (120.0 - s.tsat);
    let m_star = q_star / (s.hg - h_dome);
    for k in [1.0 - 1e-3, 1.0 + 1e-3] {
        assert_derivatives(
            &format!("dome edge at ṁ*·{k}"),
            &x(m_star * k, UA, 120.0, h_dome),
            PathRegion::Dome,
        );
    }
    let i = inlet_at(&f, h_liq);
    let dt0 = 120.0 - i.t;
    let ln = (dt0 / (dt0 - (s.hf - h_liq) / i.cp)).dln();
    let m_edge = UA / (i.cp * ln);
    for k in [1.0 - 1e-3, 1.0 + 1e-3] {
        assert_derivatives(
            &format!("liquid edge at ṁ_e·{k}"),
            &x(m_edge * k, UA, 120.0, h_liq),
            PathRegion::Liquid,
        );
    }
}

// ---- networks --------------------------------------------------------------

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

fn node(id: &str, kind: &str, p: f64, t: f64, extra: Value) -> Value {
    let mut n = json!({ "id": id, "type": kind, "pressure": p, "temperature": t });
    if kind == "internal" {
        n["volume"] = json!(1e-3);
    }
    for (k, v) in extra.as_object().unwrap() {
        n[k] = v.clone();
    }
    n
}

/// Steady: saturated nitrogen (2.2 bar, quality 0.5) fed through a pipe
/// into node `sat`, a heated pipe (UA = 20 W/K, wall at 120 K) to `mid`,
/// drawn off at 1.2 g/s by a flow source.  The heated pipe dries the stream
/// out over the first sixth of its length and superheats the vapor.  With
/// `mixture`, `sat`, `mid` and `out` are He–N₂ mixture nodes holding no
/// helium.
fn drying_pipe(mixture: bool) -> Value {
    let n2 = if mixture {
        json!({ "fluid": "n2" })
    } else {
        json!({})
    };
    let mut inlet = node("inlet", "boundary", 2.2e5, 0.0, n2);
    inlet.as_object_mut().unwrap().remove("temperature");
    inlet["quality"] = json!(0.5);
    let gas = if mixture {
        json!({ "fluid": "gas", "massFractions": { "he": 0.0, "n2": 1.0 } })
    } else {
        json!({})
    };
    let mut m = json!({
        "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "nodes": [
            inlet,
            node("sat", "internal", 2.1e5, 90.0, gas.clone()),
            node("mid", "internal", 2.0e5, 110.0, gas.clone()),
            node("out", "boundary", 1e5, 300.0, gas),
        ],
        "branches": [
            { "id": "feed", "from": "inlet", "to": "sat", "component": { "type": "pipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6 } },
            { "id": "hp", "from": "sat", "to": "mid", "component": { "type": "heatedPipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6, "ua": 20.0, "wallTemperature": 120.0 } },
            { "id": "vent", "from": "mid", "to": "out", "component": { "type": "flowSource", "massFlow": 1.2e-3 } }
        ]
    });
    if mixture {
        m["fluids"] = json!({
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        });
    }
    m
}

#[test]
fn a_network_heated_pipe_that_dries_out_its_stream_closes_the_energy_balance() {
    let r = steady(&cfg(drying_pipe(false)));
    assert!(r.converged);
    let f = n2();
    let (sat, mid) = (&r.nodes["sat"], &r.nodes["mid"]);
    let h_sat = sat.properties.enthalpy.unwrap();
    let h_mid = mid.properties.enthalpy.unwrap();
    assert_eq!(
        f.state_ph(sat.pressure, h_sat).unwrap().phase,
        FluidPhase::TwoPhase
    );
    assert!(
        h_mid > f.saturation(sat.pressure).unwrap().hg,
        "superheated"
    );
    // Reference: the steady energy balance ṁ (h_mid − h_sat) = Q, with Q the
    // law at the solved inlet state; 1e-9 relative (the solve's tolerance
    // is 1e-10).
    let mdot = r.branches["hp"].mdot;
    let ph = f.state_ph(sat.pressure, h_sat).unwrap();
    let q = pipe_with(20.0, 120.0)
        .branch_heat(mdot, ph.t, 0.0, Some(&f), Some(sat.pressure), Some(h_sat))
        .unwrap();
    assert!(
        rel(mdot * (h_mid - h_sat), q) < 1e-9,
        "ṁΔh {} vs Q {q}",
        mdot * (h_mid - h_sat)
    );
    // Bounded by the dry-out heat plus the vapor's approach to the wall,
    // far below UA ΔT = 727 W.
    let s = f.saturation(sat.pressure).unwrap();
    assert!(q < mdot * (s.hg + s.cpg * (120.0 - s.tsat) - h_sat));
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

#[test]
fn a_drying_heated_pipe_at_a_pure_nitrogen_mixture_node_matches_the_pure_fluid() {
    // Reference: the same network on pure HEOS nitrogen.  1e-9 relative in
    // P, T, ρ and h, 2e-10 kg/s in ṁ: the Dalton state at Y = (0, 1) is
    // nitrogen's HEOS state through the mixture flash (converged to 1e-13),
    // and the dome edges are nitrogen's.
    let rm = steady(&cfg(drying_pipe(true)));
    let rp = steady(&cfg(drying_pipe(false)));
    assert!(rm.converged && rp.converged);
    assert_eq!(rm.nodes["sat"].mass_fractions.as_ref().unwrap()["he"], 0.0);
    let same = |a: &SteadyResult, b: &SteadyResult| {
        for (id, na) in &a.nodes {
            let nb = &b.nodes[id];
            assert!(rel(na.pressure, nb.pressure) < 1e-9, "P at {id}");
            assert!(rel(na.temperature, nb.temperature) < 1e-9, "T at {id}");
            assert!(rel(na.density, nb.density) < 1e-9, "ρ at {id}");
            if let (Some(ha), Some(hb)) = (na.properties.enthalpy, nb.properties.enthalpy) {
                assert!(rel(ha, hb) < 1e-9, "h at {id}: {ha} vs {hb}");
            }
        }
        for (id, ba) in &a.branches {
            let mb = b.branches[id].mdot;
            assert!((ba.mdot - mb).abs() <= 2e-10, "ṁ at {id}");
        }
    };
    same(&rm, &rp);
}

#[test]
fn a_heated_pipe_at_a_pure_nitrogen_mixture_stream_takes_the_pure_fluids_heat() {
    // The component alone, at the dome and vapor states of the closed-form
    // cases (the mixture flash does not converge from its default seed in
    // compressed liquid).  Reference: pure HEOS nitrogen, 1e-9 relative (the
    // mixture flash converges to 1e-13; the dome edges are nitrogen's own).
    let f = n2();
    let mix = Arc::new(DaltonMixture::new(&["Helium", "Nitrogen"]).unwrap());
    let m: SharedFluid = Arc::new(mix.at_composition(&[0.0, 1.0]).unwrap());
    for (h, mdot, ua, t_w) in [
        (f.enthalpy_pq(P, 0.5).unwrap(), 2e-4, UA, 120.0),
        (f.enthalpy_pq(P, 0.5).unwrap(), 2e-4, UA, 70.0),
        (f.enthalpy_pq(P, 0.02).unwrap(), 1e-4, 20.0, 70.0),
        (f.enthalpy_pq(P, 0.98).unwrap(), 1e-4, 20.0, 120.0),
        (f.enthalpy(P, 100.0).unwrap(), 1e-4, 20.0, 70.0),
    ] {
        let hp = pipe_with(ua, t_w);
        let qp = heat_at(&hp, &f, mdot, h);
        let qm = heat_at(&hp, &m, mdot, h);
        assert!(rel(qm, qp) < 1e-9, "h {h}: mixture {qm} vs pure {qp}");
    }
}

#[test]
fn the_heat_through_dry_out_is_continuous_as_helium_vanishes() {
    // A dome inlet that dries out, one near the dew edge, and a subcooled
    // liquid, as He–N₂ streams at Y_He = 0, 1e-9 and 2e-9.  Continuity at
    // Y_He → 0, as `mixture_pure_limit`'s: the step from 0 to 1e-9 is at
    // most twice the step from 1e-9 to 2e-9 plus 1e-9 of Q (a jump at 0⁺
    // makes the first step the larger; the flashes resolve Q to about
    // 1e-12).  At Y_He = 1e-2 the bubble edge lies below nitrogen's triple
    // point and the heat is still finite.
    let f = n2();
    let mix = Arc::new(DaltonMixture::new(&["Helium", "Nitrogen"]).unwrap());
    let at = |yh: f64| -> SharedFluid { Arc::new(mix.at_composition(&[yh, 1.0 - yh]).unwrap()) };
    for (h, mdot, ua, t_w) in [
        (f.enthalpy_pq(P, 0.5).unwrap(), 2e-4, UA, 120.0),
        (f.enthalpy_pq(P, 0.98).unwrap(), 1e-4, 20.0, 120.0),
        (f.enthalpy(P, 80.0).unwrap(), 1e-4, 20.0, 120.0),
    ] {
        let hp = pipe_with(ua, t_w);
        let q: Vec<f64> = [0.0, 1e-9, 2e-9]
            .iter()
            .map(|&yh| heat_at(&hp, &at(yh), mdot, h))
            .collect();
        let (d1, d2) = ((q[1] - q[0]).abs(), (q[2] - q[1]).abs());
        assert!(d1 <= 2.0 * d2 + 1e-9 * q[0].abs(), "h {h}: {q:?}");
        assert!(d1 > 0.0, "h {h}: the helium moves the heat");
        assert!(rel(q[0], heat_at(&hp, &f, mdot, h)) < 1e-9, "h {h}");
        assert!(heat_at(&hp, &at(1e-2), mdot, h).is_finite(), "h {h}");
    }
}
