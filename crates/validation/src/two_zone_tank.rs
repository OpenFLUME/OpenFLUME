//! Two-zone (liquid + ullage) tank cases of the two-zone tank report.
//!
//! - SINDA/FLUINT Sample Problem F with a native two-zone tank
//!   (`examples/lh2-tank-no-vent-fill-two-zone-tank.fn`) against the deck at
//!   15 min and against the logic emulation (`lh2-tank-no-vent-fill.fn`).
//! - The K-Site self-pressurization tests of Hasan, Lin & Van Dresar (NASA
//!   TM-103804, 1991, Table 1) with the tank split into a liquid and an
//!   ullage zone, at the two bounds of the surface heat-transfer
//!   coefficient.
//! - The closed-form bounds of Van Dresar & Haberbusch (NASA TM-106476,
//!   1994): the thermal-equilibrium model (their Eqs. 3–5) against the tank
//!   at a large surface coefficient, and the ideal model (Eq. 1) against the
//!   tank at zero surface coefficient.
//! - N₂O blowdowns of Zimmerman (PhD dissertation, Stanford 2015, Table A.1)
//!   against the equilibrium tank.
//!
//! No case uses an interfacial coefficient from a source: none of the
//! sources gives one.  Each case runs at h = 0 (no surface exchange) and at
//! a coefficient large enough that the tank is within the stated tolerance
//! of its equilibrium limit, and reports those two runs as bounds.

use openflume_core::math::DetMath;
use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_heos::{HeosState, InputPair};
use serde_json::{Value, json};

use crate::TransientSolver;
use crate::data::{digitized, js_number, js_trim};
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};
use crate::tank_self_pressurization::{HASAN_TANK, HasanCase, analytic_homogeneous_rate};

/// Standard gravity \[m/s²\] (3rd CGPM, 1901): every case is a ground test
/// with the tank axis vertical.
const STANDARD_GRAVITY: f64 = 9.806_65;

fn last(v: &[f64]) -> f64 {
    v[v.len() - 1]
}

fn network(name: &str, v: Value) -> Result<NetworkConfig> {
    let cfg = decode_config(name, v)?;
    require_valid(name, &cfg)?;
    Ok(cfg)
}

fn node_series<'a>(
    r: &'a TransientResult,
    id: &str,
) -> Result<&'a openflume_core::schema::TransientNodeResult> {
    r.nodes
        .get(id)
        .ok_or_else(|| Error::Network(format!("result has no node {id}")))
}

fn tank_series<'a>(
    r: &'a TransientResult,
    id: &str,
) -> Result<&'a openflume_core::schema::TankTransientResult> {
    r.tanks
        .as_ref()
        .and_then(|t| t.get(id))
        .ok_or_else(|| Error::Network(format!("result has no tank {id}")))
}

fn branch_mdot<'a>(r: &'a TransientResult, id: &str) -> Result<&'a [f64]> {
    r.branches
        .get(id)
        .map(|b| b.mdot.as_slice())
        .ok_or_else(|| Error::Network(format!("result has no branch {id}")))
}

/// ∫ṁ dt by the trapezoid rule over the result's samples \[kg\].  A
/// backward-Euler step carries its end-of-step flow over the whole step, so
/// the step sum Σ ṁ_k Δt_k is the mass the solver moved; the samples at
/// t = 0 are the flow seed.
fn step_mass(r: &TransientResult, mdot: &[f64]) -> f64 {
    let mut m = 0.0;
    for k in 1..r.times.len() {
        m += mdot[k] * (r.times[k] - r.times[k - 1]);
    }
    m
}

// ---------------------------------------------------------------------------
// SINDA/FLUINT Sample Problem F
// ---------------------------------------------------------------------------

const PSI: f64 = 6894.757293168;
const RANKINE: f64 = 5.0 / 9.0;
const LBM_HR: f64 = 0.45359237 / 3600.0;

/// The native two-zone tank example.
pub const SAMPLE_F_NATIVE: &str = "lh2-tank-no-vent-fill-two-zone-tank";
/// The logic emulation of the same deck.
pub const SAMPLE_F_EMULATION: &str = "lh2-tank-no-vent-fill";

/// One state of Sample F at 15 min, in the deck's units: fill fraction,
/// tank pressure \[psia\], vapor and liquid temperatures \[R\], TVS flow
/// \[lbm/hr\].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleFState {
    pub fill: f64,
    pub pressure: f64,
    pub vapor_temperature: f64,
    pub liquid_temperature: f64,
    pub tvs_flow: f64,
}

impl SampleFState {
    pub fn values(&self) -> [f64; 5] {
        [
            self.fill,
            self.pressure,
            self.vapor_temperature,
            self.liquid_temperature,
            self.tvs_flow,
        ]
    }
}

/// The deck's user-file table at 15 min (C&R Technologies, *SINDA/FLUINT
/// User's Sample Problem Appendix Manual*, Problem F; the values the
/// benchmarks report and `crates/core/tests/lh2_storage_tank.rs` use).
pub const SAMPLE_F_DECK: SampleFState = SampleFState {
    fill: 0.739,
    pressure: 59.721,
    vapor_temperature: 47.387,
    liquid_temperature: 38.098,
    tvs_flow: 0.0522,
};

/// The native tank's state at the end of the run (t = 900 s).
pub fn sample_f_native(r: &TransientResult) -> Result<SampleFState> {
    let t = tank_series(r, "tank")?;
    Ok(SampleFState {
        fill: last(&t.fill_fraction),
        pressure: last(&node_series(r, "tankVap")?.pressure) / PSI,
        vapor_temperature: last(&node_series(r, "tankVap")?.temperature) / RANKINE,
        liquid_temperature: last(&node_series(r, "tankLiq")?.temperature) / RANKINE,
        tvs_flow: last(branch_mdot(r, "tvs")?) / LBM_HR,
    })
}

/// The emulation's state at the end of the run, from its registers.
pub fn sample_f_emulation(r: &TransientResult) -> Result<SampleFState> {
    let g = r
        .final_registers
        .as_ref()
        .ok_or_else(|| Error::Network("emulation result has no registers".into()))?;
    let reg = |k: &str| -> Result<f64> {
        g.get(k)
            .copied()
            .ok_or_else(|| Error::Network(format!("emulation has no register {k}")))
    };
    Ok(SampleFState {
        fill: reg("fillFrac")?,
        pressure: reg("Ptank")? / PSI,
        vapor_temperature: reg("TV")? / RANKINE,
        liquid_temperature: reg("TL")? / RANKINE,
        tvs_flow: reg("mdotTvs")? / LBM_HR,
    })
}

// ---------------------------------------------------------------------------
// K-Site, TM-103804
// ---------------------------------------------------------------------------

const H2: &str = "ParaHydrogen";

/// The K-Site tank as a spheroid with the stated axis ratio scaled uniformly
/// to the stated volume, the choice of the lumped report
/// (`tank_self_pressurization::hasan_wall_area`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KSiteGeometry {
    /// Equatorial and polar semi-axes \[m\].
    pub a: f64,
    pub c: f64,
    /// Uniform scale applied to the stated dimensions.
    pub scale: f64,
    /// Volume of the stated dimensions before scaling \[m³\].
    pub stated_volume: f64,
    /// Liquid level above the bottom at the initial fill \[m\].
    pub level: f64,
    /// Wall area wetted at the initial fill and the whole wall area \[m²\].
    pub wetted_area: f64,
    pub area: f64,
}

/// Area of the spheroid x²/a² + z²/c² = 1 between its bottom z = −c and
/// height z \[m²\]: ∫ 2π √(a²(1 − ζ²/c²) + a⁴ζ²/c⁴) dζ, Simpson's rule
/// on 4000 panels.  The integrand is smooth up to the poles; on the whole
/// spheroid the rule agrees with the closed form to 1e-12 relative.
pub fn spheroid_band_area(a: f64, c: f64, z: f64) -> f64 {
    let f = |s: f64| {
        let r2 = a * a * (1.0 - s * s / (c * c));
        let rr = a * a * s / (c * c);
        2.0 * std::f64::consts::PI * (r2.max(0.0) + rr * rr).sqrt()
    };
    let n = 4000;
    let h = (z + c) / f64::from(n);
    let mut s = f(-c) + f(z);
    for i in 1..n {
        let w = if i % 2 == 1 { 4.0 } else { 2.0 };
        s += w * f(-c + f64::from(i) * h);
    }
    s * h / 3.0
}

/// Closed-form area of an oblate spheroid with a > c \[m²\].
pub fn oblate_spheroid_area(a: f64, c: f64) -> f64 {
    let e = (1.0 - (c * c) / (a * a)).sqrt();
    let pi = std::f64::consts::PI;
    2.0 * pi * a * a + ((pi * c * c) / e) * ((1.0 + e) / (1.0 - e)).dln()
}

/// Semi-axes of the K-Site spheroid scaled to the stated volume, the scale
/// and the volume of the stated dimensions.
fn ksite_axes() -> (f64, f64, f64, f64) {
    let a0 = HASAN_TANK.major_diameter / 2.0;
    let c0 = a0 / HASAN_TANK.axis_ratio;
    let stated_volume = (4.0 / 3.0) * std::f64::consts::PI * a0 * a0 * c0;
    let scale = (HASAN_TANK.volume / stated_volume).dcbrt();
    (a0 * scale, c0 * scale, scale, stated_volume)
}

/// Height above the center of the K-Site spheroid's liquid surface at
/// liquid volume fraction `fill` \[m\]: the volume below z,
/// π a²/c² (c²(z + c) − (z³ + c³)/3), equals fill·V, by bisection.
fn ksite_surface(fill: f64) -> f64 {
    let (a, c, ..) = ksite_axes();
    let pi = std::f64::consts::PI;
    let v = (4.0 / 3.0) * pi * a * a * c;
    let below = |z: f64| pi * a * a / (c * c) * (c * c * (z + c) - (z * z * z + c * c * c) / 3.0);
    let (mut lo, mut hi) = (-c, c);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if below(mid) < fill * v {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Wall area of the K-Site spheroid below the liquid surface at `fill` \[m²\].
pub fn ksite_wetted_area(fill: f64) -> f64 {
    let (a, c, ..) = ksite_axes();
    spheroid_band_area(a, c, ksite_surface(fill))
}

pub fn ksite_geometry() -> KSiteGeometry {
    let (a, c, scale, stated_volume) = ksite_axes();
    let phi = HASAN_TANK.liquid_volume_fraction;
    KSiteGeometry {
        a,
        c,
        scale,
        stated_volume,
        level: ksite_surface(phi) + c,
        wetted_area: ksite_wetted_area(phi),
        area: oblate_spheroid_area(a, c),
    }
}

/// The surface coefficient of the equilibrium bound of the K-Site runs
/// \[W/(m²·K)\].  It is a numerical limit, not a property of the tank: at it
/// the rise rate is within 1e-3 of the analytic homogeneous rate, and at a
/// tenth of it the gap is ten times larger (both reported).
pub const KSITE_H_EQUILIBRIUM: f64 = 1.0e5;

/// The K-Site tank split into a liquid zone (83.5 % of the volume) and an
/// ullage, both saturated at the lower end of the pressure range, with the
/// uniform wall heat flux q split by the wall area each zone wets at the
/// initial level, surface coefficient `h` on both sides, and a closed valve
/// to a boundary (a network needs one).  `steps` fixed steps across the
/// homogeneous traverse time, run to 1.5 times it.
pub fn ksite_config(c: &HasanCase, h: f64, steps: usize) -> Result<NetworkConfig> {
    let g = ksite_geometry();
    let phi = HASAN_TANK.liquid_volume_fraction;
    let v = HASAN_TANK.volume;
    let analytic = analytic_homogeneous_rate(c)?;
    let t_traverse = (c.p_high - c.p_low) / analytic;
    let dt = t_traverse / steps as f64;
    let name = "K-Site two-zone self-pressurization";
    network(
        name,
        json!({
            "meta": { "name": name, "version": 2 },
            "settings": {
                "mode": "transient", "dt": dt, "endTime": 1.5 * t_traverse,
                "timeStepping": "fixed", "tolerance": 1e-9, "maxIterations": 200,
            },
            "fluid": { "model": "realFluid", "params": { "fluidName": H2 } },
            "nodes": [
                { "id": "liq", "type": "internal", "x": 0, "y": 100, "pressure": c.p_low,
                  "quality": 0, "volume": phi * v, "heatInput": c.heat_flux * g.wetted_area },
                { "id": "ull", "type": "internal", "x": 0, "y": 0, "pressure": c.p_low,
                  "quality": 1, "volume": (1.0 - phi) * v,
                  "heatInput": c.heat_flux * (g.area - g.wetted_area) },
                { "id": "vent", "type": "boundary", "x": 100, "y": 0, "pressure": c.p_low, "quality": 1 },
            ],
            "tanks": [{
                "id": "tank", "type": "twoZone", "liquid": "liq", "ullage": "ull",
                "geometry": { "shape": "spheroid", "diameter": 2.0 * g.a },
                "fillLimits": [0.02, 0.98],
                "interface": { "liquidSide": { "law": "constant", "h": h },
                               "vaporSide": { "law": "constant", "h": h } },
                "acceleration": STANDARD_GRAVITY,
            }],
            "branches": [{
                "id": "v", "from": "ull", "to": "vent",
                "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0 },
            }],
        }),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct KSiteResult {
    pub case: HasanCase,
    pub h: f64,
    /// Rise rate across the stated range \[Pa/s\]: the range over the time
    /// to traverse it.
    pub rate: f64,
    pub analytic: f64,
    pub converged: bool,
    /// Liquid fill at t = 0 and at the crossing of the upper pressure.
    pub fill_start: f64,
    pub fill_end: f64,
    /// Ullage and liquid temperatures at the crossing \[K\], and the
    /// saturation temperature there.
    pub ullage_temperature: f64,
    pub liquid_temperature: f64,
    pub surface_temperature: f64,
    /// Largest |ṁ| through the closed valve after t = 0 \[kg/s\].
    pub valve_leak: f64,
}

fn crossing(times: &[f64], p: &[f64], target: f64) -> Option<(usize, f64)> {
    for k in 1..p.len() {
        if p[k - 1] < target && p[k] >= target {
            let f = (target - p[k - 1]) / (p[k] - p[k - 1]);
            return Some((k, times[k - 1] + f * (times[k] - times[k - 1])));
        }
    }
    None
}

/// Steps across the homogeneous traverse time.  The equilibrium bound
/// crosses the range in about that time; the zero-exchange bound crosses it
/// up to twenty times faster and so in no fewer than 60 steps.
pub const KSITE_STEPS: usize = 1200;

pub fn solve_ksite(
    solve: TransientSolver<'_>,
    c: &HasanCase,
    h: f64,
    steps: usize,
) -> Result<KSiteResult> {
    let analytic = analytic_homogeneous_rate(c)?;
    let res = solve(&ksite_config(c, h, steps)?)?;
    let p = &node_series(&res, "ull")?.pressure;
    let (k, t_high) = crossing(&res.times, p, c.p_high).ok_or_else(|| {
        Error::Network(format!(
            "K-Site q = {} W/m², h = {h}: the pressure never reached the upper end",
            c.heat_flux
        ))
    })?;
    let t = tank_series(&res, "tank")?;
    let valve = branch_mdot(&res, "v")?;
    Ok(KSiteResult {
        case: *c,
        h,
        rate: (c.p_high - p[0]) / t_high,
        analytic,
        converged: res.converged,
        fill_start: t.fill_fraction[0],
        fill_end: t.fill_fraction[k],
        ullage_temperature: node_series(&res, "ull")?.temperature[k],
        liquid_temperature: node_series(&res, "liq")?.temperature[k],
        surface_temperature: t.surface_temperature[k],
        valve_leak: valve.iter().skip(1).fold(0.0, |m, x| m.max(x.abs())),
    })
}

// ---------------------------------------------------------------------------
// Van Dresar & Haberbusch, TM-106476
// ---------------------------------------------------------------------------

/// A pressurization case of TM-106476: tank volume, initial fill F1 and
/// pressure P1 (saturated), pressurant at P2 and T_in into the ullage, ramp
/// to P2 and expulsion of liquid at constant pressure to fill F2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VanDresarCase {
    pub label: &'static str,
    pub volume: f64,
    pub f1: f64,
    /// Liquid mass expelled \[kg\]; 0 for a ramp.
    pub expelled: f64,
    pub p1: f64,
    pub p2: f64,
    pub t_in: f64,
}

/// The conditions printed for Van Dresar & Haberbusch's Fig. 2 (p. 7):
/// 4.89 m³ tank, 100 kPa initial pressure, 285 K pressurant, hydrogen.
/// Fig. 2's pressurant is normal hydrogen; every state here is
/// para-hydrogen, so the cases check the bounds' equations, not Fig. 2.
pub const VD_VOLUME: f64 = 4.89;
pub const VD_P1: f64 = 100.0e3;
pub const VD_T_IN: f64 = 285.0;
/// The ramp and expulsion pressure of the cases \[Pa\].
pub const VD_P2: f64 = 200.0e3;

/// Which bound a Van Dresar case checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VanDresarBound {
    /// Thermal equilibrium, Eqs. (3)–(5), at a large surface coefficient.
    Equilibrium,
    /// Ideal, Eq. (1), at zero surface coefficient.
    Ideal,
}

/// The cases: ramps from 100 to 200 kPa and constant-pressure expulsions
/// to F2 ≈ 0.05 (Fig. 3's final fill).  The equilibrium bound starts at
/// F1 = 0.85, Fig. 2's initial fill: at F1 = 0.95 the condensed pressurant
/// and the warmed liquid of the equilibrium ramp fill the tank past 0.99
/// (TM-106476 p. 3 bounds F1 at about 0.95 for this reason).  The ideal
/// bound starts at F1 = 0.95 and 0.99; the ramp at F1 = 0.85 shows the
/// mixing of the initial vapor outside that range ([`ideal_bound`]).
pub fn van_dresar_cases() -> Result<Vec<(VanDresarBound, VanDresarCase)>> {
    let mut st = HeosState::by_name(H2)?;
    st.update(InputPair::PQ, VD_P1, 0.0)?;
    let rho_f = st.rhomass();
    let case = |label, f1: f64, f2: Option<f64>| VanDresarCase {
        label,
        volume: VD_VOLUME,
        f1,
        expelled: f2.map_or(0.0, |f2| (f1 - f2) * VD_VOLUME * rho_f),
        p1: VD_P1,
        p2: VD_P2,
        t_in: VD_T_IN,
    };
    use VanDresarBound::{Equilibrium, Ideal};
    Ok(vec![
        (Equilibrium, case("ramp, F1 = 0.85", 0.85, None)),
        (
            Equilibrium,
            case("ramp and expulsion, F1 = 0.85", 0.85, Some(0.05)),
        ),
        (Ideal, case("ramp, F1 = 0.85", 0.85, None)),
        (
            Ideal,
            case("ramp and expulsion, F1 = 0.95", 0.95, Some(0.05)),
        ),
        (
            Ideal,
            case("ramp and expulsion, F1 = 0.99", 0.99, Some(0.05)),
        ),
    ])
}

/// Saturation properties at P: (ρ_f, ρ_g, u_f, u_g, h_f).
fn sat(p: f64) -> Result<(f64, f64, f64, f64, f64)> {
    let mut st = HeosState::by_name(H2)?;
    st.update(InputPair::PQ, p, 0.0)?;
    let (rf, uf, hf) = (st.rhomass(), st.umass()?, st.hmass()?);
    st.update(InputPair::PQ, p, 1.0)?;
    let (rg, ug) = (st.rhomass(), st.umass()?);
    Ok((rf, rg, uf, ug, hf))
}

/// Pressurant inlet enthalpy h(P2, T_in) \[J/kg\] and density ρ(P2, T_in).
fn inlet(c: &VanDresarCase) -> Result<(f64, f64)> {
    let mut st = HeosState::by_name(H2)?;
    st.update(InputPair::PT, c.p2, c.t_in)?;
    Ok((st.hmass()?, st.rhomass()))
}

/// Thermal-equilibrium pressurant mass, TM-106476 Eqs. (3)–(5) (p. 4) with
/// m_o given: mass, energy and volume of a final state saturated at
/// `p_final`, linear in (m_p, m_l2, m_a2).  The pressurant enters at
/// h(P2, T_in) and the expelled liquid leaves saturated at `p_final`,
/// h_o = h_f, the constant-pressure expulsion of the model.
pub fn equilibrium_bound(c: &VanDresarCase, p_final: f64) -> Result<f64> {
    let (rf1, rg1, uf1, ug1, _) = sat(c.p1)?;
    let (rf2, rg2, uf2, ug2, hf2) = sat(p_final)?;
    let (h_in, _) = inlet(c)?;
    let (ml1, ma1) = (c.f1 * c.volume * rf1, (1.0 - c.f1) * c.volume * rg1);
    let m1 = ml1 + ma1;
    let u1 = ml1 * uf1 + ma1 * ug1;
    let mo = c.expelled;
    // With M = m1 + m_p − m_o the final mass, Eq. (5) gives
    // m_l2 = (V − M v_g)/(v_f − v_g) = α + β M, so the final energy is
    // U2 = α(u_f − u_g) + M k with k = β(u_f − u_g) + u_g, and Eq. (4),
    // U2 = U1 + m_p h_in − m_o h_o, is linear in m_p.
    let (vf, vg) = (1.0 / rf2, 1.0 / rg2);
    let alpha = c.volume / (vf - vg);
    let beta = -vg / (vf - vg);
    let k = beta * (uf2 - ug2) + ug2;
    Ok((u1 - mo * hf2 - alpha * (uf2 - ug2) - (m1 - mo) * k) / (k - h_in))
}

/// Liquid fraction of the final state of [`equilibrium_bound`] at
/// `p_final`: m_l2/(ρ_f V).
pub fn equilibrium_final_fill(c: &VanDresarCase, p_final: f64) -> Result<f64> {
    let mp = equilibrium_bound(c, p_final)?;
    let (rf1, rg1, ..) = sat(c.p1)?;
    let (rf2, rg2, ..) = sat(p_final)?;
    let m2 = c.f1 * c.volume * rf1 + (1.0 - c.f1) * c.volume * rg1 + mp - c.expelled;
    let (vf, vg) = (1.0 / rf2, 1.0 / rg2);
    let ml2 = (c.volume - m2 * vg) / (vf - vg);
    Ok(ml2 * vf / c.volume)
}

/// Ideal pressurant mass, TM-106476 Eq. (1) (p. 3): m_p = ρ_b2 V [1 − F2 −
/// (ρ_a1/ρ_a2)(1 − F1)], ρ_a1 saturated vapor at P1, ρ_a2 at P2 on the
/// isentrope of the initial vapor, ρ_b2 the pressurant at (P2, T_in).  F2
/// is `f2`, the final liquid fraction of the solved tank (Eq. 1's liquid
/// volume is constant apart from the expelled volume; TM-106476 p. 3).
///
/// A two-zone tank at h = 0 mixes the initial vapor and the pressurant in
/// one ullage, where Eq. 1 keeps them apart, so the two agree only as the
/// initial vapor's share of the ullage vanishes (F1 → 1); TM-106476 bounds
/// F1 at about 0.95 for the equilibrium model (p. 3).
pub fn ideal_bound(c: &VanDresarCase, f2: f64) -> Result<f64> {
    let mut st = HeosState::by_name(H2)?;
    st.update(InputPair::PQ, c.p1, 1.0)?;
    let rho_a1 = st.rhomass();
    let s1 = st.smass()?;
    st.update(InputPair::PSmass, c.p2, s1)?;
    let rho_a2 = st.rhomass();
    let (_, rho_b2) = inlet(c)?;
    Ok(rho_b2 * c.volume * (1.0 - f2 - (rho_a1 / rho_a2) * (1.0 - c.f1)))
}

/// Eq. (1)'s assumptions with the initial vapor and the pressurant mixed
/// in one adiabatic ullage, the ullage of a two-zone tank at h = 0 (a
/// derivation of this report, not of TM-106476).  The ullage gains the
/// pressurant's enthalpy at h(P2, T_in) and does the work of the expulsion
/// at P2: U2 = m_a1 u_a1 + m_p h_in − P2 (V_U2 − V_U1), with
/// V_U2 = (1 − F2) V, and m_p is the mass at which the ullage state
/// (M/V_U2, U2/M) is at P2, by bisection on HEOS (ρ, u) states.  The
/// compression of the liquid in the ramp is charged at P2 as well, an
/// error below 1e-4 of the pressurant energy for these cases.
pub fn mixed_ullage_bound(c: &VanDresarCase, f2: f64) -> Result<f64> {
    let mut st = HeosState::by_name(H2)?;
    st.update(InputPair::PQ, c.p1, 1.0)?;
    let (rho_a1, u_a1) = (st.rhomass(), st.umass()?);
    let (h_in, _) = inlet(c)?;
    let (vu1, vu2) = ((1.0 - c.f1) * c.volume, (1.0 - f2) * c.volume);
    let ma1 = rho_a1 * vu1;
    let mut p_of = |mp: f64| -> Result<f64> {
        let m = ma1 + mp;
        let u = ma1 * u_a1 + mp * h_in - c.p2 * (vu2 - vu1);
        st.update(InputPair::DmassUmass, m / vu2, u / m)?;
        Ok(st.p())
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    while p_of(hi)? < c.p2 {
        hi *= 2.0;
    }
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if p_of(mid)? < c.p2 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(0.5 * (lo + hi))
}

/// The surface coefficient of the equilibrium runs of the Van Dresar cases
/// \[W/(m²·K)\], a numerical limit (see [`KSITE_H_EQUILIBRIUM`]); a tenth of
/// it is reported alongside.
pub const VD_H_EQUILIBRIUM: f64 = 1.0e5;

/// Durations of the Van Dresar runs \[s\]: ramp and expulsion, and the
/// settling period of the ideal runs; the fixed step.
const VD_RAMP: f64 = 6000.0;
const VD_EXPEL: f64 = 6000.0;
const VD_SETTLE: f64 = 3000.0;
const VD_DT: f64 = 10.0;

fn van_dresar_network(
    c: &VanDresarCase,
    h: f64,
    end: f64,
    inflow: Value,
    outflow: Value,
) -> Result<NetworkConfig> {
    let name = "Van Dresar pressurant bound";
    network(
        name,
        json!({
            "meta": { "name": name, "version": 2 },
            "settings": {
                "mode": "transient", "dt": VD_DT, "endTime": end,
                "timeStepping": "fixed", "tolerance": 1e-9, "maxIterations": 200,
            },
            "fluid": { "model": "realFluid", "params": { "fluidName": H2 } },
            "nodes": [
                { "id": "press", "type": "boundary", "x": 0, "y": -100, "pressure": c.p2, "temperature": c.t_in },
                { "id": "liq", "type": "internal", "x": 0, "y": 100, "pressure": c.p1,
                  "quality": 0, "volume": c.f1 * c.volume },
                { "id": "ull", "type": "internal", "x": 0, "y": 0, "pressure": c.p1,
                  "quality": 1, "volume": (1.0 - c.f1) * c.volume },
                { "id": "sink", "type": "boundary", "x": 100, "y": 100, "pressure": 50.0e3, "quality": 0 },
            ],
            "tanks": [{
                "id": "tank", "type": "twoZone", "liquid": "liq", "ullage": "ull",
                "geometry": { "shape": "sphere" },
                "fillLimits": [0.01, 0.995],
                "interface": { "liquidSide": { "law": "constant", "h": h },
                               "vaporSide": { "law": "constant", "h": h } },
                "acceleration": STANDARD_GRAVITY,
            }],
            "branches": [
                { "id": "in", "from": "press", "to": "ull", "component": inflow },
                { "id": "out", "from": "liq", "to": "sink",
                  "component": { "type": "flowSource", "massFlow": 0.0, "massFlowSchedule": outflow } },
            ],
        }),
    )
}

/// `[[t, ṁ], …]` of a flow that is 0 until `t0`, `rate` from one step
/// later to `t1`, and 0 from one step after that.
fn pulse(t0: f64, t1: f64, rate: f64) -> Value {
    json!([
        [0.0, 0.0],
        [t0, 0.0],
        [t0 + VD_DT, rate],
        [t1, rate],
        [t1 + VD_DT, 0.0]
    ])
}

/// The tank as a sphere of the case volume, liquid and ullage saturated at
/// P1, an adiabatic wall, the pressurant from a boundary at (P2, T_in)
/// into the ullage, and the expelled liquid drawn by a flow source at a
/// constant rate after the ramp.
///
/// Equilibrium runs (`h > 0`): the pressurant is a flow source at the
/// constant rates the equilibrium bound needs for the ramp and for the
/// expulsion at P2, and the run ends with the expulsion, so the tank never
/// sits at rest.  The bound is then evaluated at the final pressure the
/// tank reaches and compared with the pressurant that entered.  A
/// saturated two-zone tank at rest puts both complementarity pairs
/// (separation and rain-out) at their corner, where Newton stalls.
///
/// Ideal runs (`h = 0`): the pressurant enters through a 20 mm, 1 m pipe
/// from the boundary at P2, which holds the tank at P2 during the
/// expulsion, and a settling period lets the ramp finish at P2.
pub fn van_dresar_config(c: &VanDresarCase, h: f64) -> Result<NetworkConfig> {
    let expel = c.expelled > 0.0;
    let t_expel = if expel { VD_EXPEL } else { 0.0 };
    let t2 = VD_RAMP + t_expel;
    let out = if expel {
        pulse(VD_RAMP, t2, c.expelled / VD_EXPEL)
    } else {
        json!([[0.0, 0.0], [t2, 0.0]])
    };
    if h > 0.0 {
        let ramp = equilibrium_bound(
            &VanDresarCase {
                expelled: 0.0,
                ..*c
            },
            c.p2,
        )?;
        let total = equilibrium_bound(c, c.p2)?;
        // A backward-Euler step moves its end-of-step flow, so the steps
        // ending at VD_DT … VD_RAMP move r1·VD_RAMP and those ending at
        // VD_RAMP + VD_DT … t2 move r2·VD_EXPEL: the tank reaches P2 at the
        // end of the ramp and expels at it.
        let r1 = ramp / VD_RAMP;
        let mut sched = vec![json!([0.0, 0.0]), json!([VD_DT, r1]), json!([VD_RAMP, r1])];
        if expel {
            let r2 = (total - ramp) / VD_EXPEL;
            sched.push(json!([VD_RAMP + VD_DT, r2]));
            sched.push(json!([t2, r2]));
        }
        let inflow = json!({ "type": "flowSource", "massFlow": 0.0, "massFlowSchedule": sched });
        van_dresar_network(c, h, t2, inflow, out)
    } else {
        let inflow = json!({ "type": "pipe", "length": 1.0, "diameter": 0.02, "roughness": 0.0 });
        van_dresar_network(c, h, t2 + VD_SETTLE, inflow, out)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VanDresarResult {
    pub case: VanDresarCase,
    pub h: f64,
    pub converged: bool,
    /// Pressurant mass into the tank \[kg\] and liquid mass drawn out.
    pub pressurant: f64,
    pub expelled: f64,
    /// Final pressure \[Pa\], fill, and the mass the run's tank gained over
    /// pressurant in minus liquid out (closure, kg).
    pub p_end: f64,
    pub f2: f64,
    pub closure: f64,
    /// The bound of the run: equilibrium at large h, ideal at h = 0.
    pub bound: f64,
    /// The mixed-ullage form of the ideal bound ([`mixed_ullage_bound`]);
    /// NaN for an equilibrium run.
    pub mixed: f64,
}

fn tank_mass(r: &TransientResult, k: usize) -> Result<f64> {
    let mut m = 0.0;
    for id in ["liq", "ull"] {
        let n = node_series(r, id)?;
        let v = n
            .volume
            .as_ref()
            .ok_or_else(|| Error::Network(format!("node {id} has no volume history")))?;
        m += n.density[k] * v[k];
    }
    Ok(m)
}

pub fn solve_van_dresar(
    solve: TransientSolver<'_>,
    c: &VanDresarCase,
    h: f64,
) -> Result<VanDresarResult> {
    let res = solve(&van_dresar_config(c, h)?)?;
    let n = res.times.len() - 1;
    let pressurant = step_mass(&res, branch_mdot(&res, "in")?);
    let expelled = step_mass(&res, branch_mdot(&res, "out")?);
    let m0 = tank_mass(&res, 0)?;
    let m1 = tank_mass(&res, n)?;
    let f2 = last(&tank_series(&res, "tank")?.fill_fraction);
    let run = VanDresarCase { expelled, ..*c };
    let p_end = last(&node_series(&res, "ull")?.pressure);
    let (bound, mixed) = if h > 0.0 {
        (equilibrium_bound(&run, p_end)?, f64::NAN)
    } else {
        (ideal_bound(&run, f2)?, mixed_ullage_bound(&run, f2)?)
    };
    Ok(VanDresarResult {
        case: *c,
        h,
        converged: res.converged,
        pressurant,
        expelled,
        p_end,
        f2,
        closure: (m1 - m0) - (pressurant - expelled),
        bound,
        mixed,
    })
}

// ---------------------------------------------------------------------------
// Zimmerman 2015, Table A.1: N₂O blowdowns
// ---------------------------------------------------------------------------

const N2O: &str = "NitrousOxide";

/// One N₂O blowdown of Table A.1.
#[derive(Debug, Clone, PartialEq)]
pub struct ZimmermanTest {
    pub test: u32,
    pub vessel: String,
    pub orifice_mm: f64,
    pub fill: f64,
    pub t_initial: f64,
    pub t_lro: f64,
    pub p_initial: f64,
    pub p_lro: f64,
    pub p_min: f64,
    pub p_max: f64,
}

const ZIMMERMAN_FILE: &str = "tank_pressurization/zimmerman2015_phd_tableA1_n2o_blowdowns.csv";

/// The N₂O rows of Table A.1 (`validation/data/digitized/tank_pressurization`).
pub fn zimmerman_tests() -> Result<Vec<ZimmermanTest>> {
    let text = digitized!("tank_pressurization/zimmerman2015_phd_tableA1_n2o_blowdowns.csv");
    let mut lines = text
        .lines()
        .filter(|l| !l.starts_with('#') && !js_trim(l).is_empty());
    let header: Vec<&str> = lines
        .next()
        .ok_or_else(|| Error::Data(format!("{ZIMMERMAN_FILE}: no header")))?
        .split(',')
        .map(js_trim)
        .collect();
    let col = |name: &str| -> Result<usize> {
        header
            .iter()
            .position(|h| *h == name)
            .ok_or_else(|| Error::Data(format!("{ZIMMERMAN_FILE}: no column {name}")))
    };
    let idx = [
        col("test")?,
        col("vessel")?,
        col("orifice_d_mm")?,
        col("fill_pct")?,
        col("Ti_C")?,
        col("tLRO_s")?,
        col("Pi_MPa")?,
        col("PLRO_MPa")?,
        col("Pmin_MPa")?,
        col("Pmax_MPa")?,
    ];
    lines
        .map(|l| {
            let cells: Vec<&str> = l.split(',').map(js_trim).collect();
            if cells.len() != header.len() {
                return Err(Error::Data(format!(
                    "{ZIMMERMAN_FILE}: row \"{l}\" is short"
                )));
            }
            let n = |i: usize| js_number(cells[idx[i]]);
            Ok(ZimmermanTest {
                test: n(0) as u32,
                vessel: cells[idx[1]].to_string(),
                orifice_mm: n(2),
                fill: n(3) / 100.0,
                t_initial: n(4) + 273.15,
                t_lro: n(5),
                p_initial: n(6) * 1e6,
                p_lro: n(7) * 1e6,
                p_min: n(8) * 1e6,
                p_max: n(9) * 1e6,
            })
        })
        .collect()
}

/// Volume \[m³\] and inner diameter \[m\] of the quartz tube (Zimmerman
/// 2015 p. 87, open internal volume) and of the flat glass gauge (p. 90,
/// the diameter of its mean cross-section).
pub fn zimmerman_vessel(vessel: &str) -> Result<(f64, f64)> {
    match vessel {
        "Quartz" => Ok((0.1808e-3, 0.0254)),
        "Glass Gauge" => Ok((1.233e-3, 0.0490)),
        other => Err(Error::Data(format!(
            "{ZIMMERMAN_FILE}: unknown vessel {other}"
        ))),
    }
}

/// Steps of the drain.
pub const ZIMMERMAN_STEPS: usize = 800;
/// The lower fill limit: the run ends when the liquid reaches it, which
/// is the liquid run-out of the model.
pub const ZIMMERMAN_FILL_MIN: f64 = 0.002;

/// The equilibrium blowdown: liquid and ullage saturated at P_i (the
/// initial state of Zimmerman et al. 2013's models, AIAA 2013-4045 p. 14),
/// an adiabatic rigid tank, saturated liquid drawn at a constant rate that
/// empties the liquid in t_LRO.  In the equilibrium tank the pressure is a
/// function of the mass drawn alone, so P_LRO does not depend on the rate
/// or on a discharge coefficient; the rate only sets the time axis.
pub fn zimmerman_config(t: &ZimmermanTest, h: f64, steps: usize) -> Result<NetworkConfig> {
    let (v, d) = zimmerman_vessel(&t.vessel)?;
    let mut st = HeosState::by_name(N2O)?;
    st.update(InputPair::PQ, t.p_initial, 0.0)?;
    let m_liquid = t.fill * v * st.rhomass();
    let rate = m_liquid / t.t_lro;
    let dt = t.t_lro / steps as f64;
    let name = "Zimmerman N2O blowdown";
    network(
        name,
        json!({
            "meta": { "name": name, "version": 2 },
            "settings": {
                "mode": "transient", "dt": dt, "endTime": t.t_lro,
                "timeStepping": "fixed", "tolerance": 1e-9, "maxIterations": 200,
            },
            "fluid": { "model": "realFluid", "params": { "fluidName": N2O } },
            "nodes": [
                { "id": "liq", "type": "internal", "x": 0, "y": 100, "pressure": t.p_initial,
                  "quality": 0, "volume": t.fill * v },
                { "id": "ull", "type": "internal", "x": 0, "y": 0, "pressure": t.p_initial,
                  "quality": 1, "volume": (1.0 - t.fill) * v },
                { "id": "atm", "type": "boundary", "x": 100, "y": 100, "pressure": 101325.0, "temperature": 290.0 },
            ],
            "tanks": [{
                "id": "tank", "type": "twoZone", "liquid": "liq", "ullage": "ull",
                "geometry": { "shape": "verticalCylinder", "diameter": d },
                "fillLimits": [ZIMMERMAN_FILL_MIN, 0.99],
                "interface": { "liquidSide": { "law": "constant", "h": h },
                               "vaporSide": { "law": "constant", "h": h } },
                "acceleration": STANDARD_GRAVITY,
            }],
            "branches": [
                { "id": "out", "from": "liq", "to": "atm", "initialMdot": rate,
                  "component": { "type": "flowSource", "massFlow": rate } },
            ],
        }),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct ZimmermanResult {
    pub test: ZimmermanTest,
    pub h: f64,
    /// Every step up to the run-out converged.
    pub converged: bool,
    /// Pressure where the liquid reaches the lower fill limit \[Pa\].
    pub p_lro: f64,
    /// Saturation pressure at the measured mean initial temperature \[Pa\].
    pub p_sat_initial: f64,
}

pub fn solve_zimmerman(
    solve: TransientSolver<'_>,
    t: &ZimmermanTest,
    h: f64,
    steps: usize,
) -> Result<ZimmermanResult> {
    let res = solve(&zimmerman_config(t, h, steps)?)?;
    let tk = tank_series(&res, "tank")?;
    let p = &node_series(&res, "ull")?.pressure;
    let f = &tk.fill_fraction;
    // The step that reaches the lower fill limit also ingests ullage gas;
    // P_LRO is the pressure of the last two samples above the limit,
    // extrapolated linearly in fill to the limit.
    let mut p_lro = f64::NAN;
    let mut steps_to_lro = 0;
    for k in 2..f.len() {
        if f[k] <= ZIMMERMAN_FILL_MIN * (1.0 + 1e-9) {
            let w = (f[k - 1] - ZIMMERMAN_FILL_MIN) / (f[k - 2] - f[k - 1]);
            p_lro = p[k - 1] - w * (p[k - 2] - p[k - 1]);
            steps_to_lro = k - 1;
            break;
        }
    }
    if !p_lro.is_finite() {
        return Err(Error::Network(format!(
            "Zimmerman test {}: the liquid never reached the lower fill limit",
            t.test
        )));
    }
    let mut st = HeosState::by_name(N2O)?;
    st.update(InputPair::QT, 0.0, t.t_initial)?;
    let certified = res
        .step_converged
        .as_ref()
        .is_some_and(|c| c.len() >= steps_to_lro && c[..steps_to_lro].iter().all(|x| *x));
    Ok(ZimmermanResult {
        test: t.clone(),
        h,
        converged: certified,
        p_lro,
        p_sat_initial: st.p(),
    })
}
