//! Scientific tier: the tabular backend against HEOS for the key fluids.
//!
//! The reference is HEOS itself (the tables are built from it; HEOS is in
//! turn verified against CoolProp by `reference_*`).  Every sample is
//! evaluated on fresh states, so results do not depend on sample order.
//!
//! Sampling, per fluid (fixed seed):
//!
//! - single-phase states drawn by region — vapour below the triple point,
//!   liquid and vapour of the saturation strip, the near-critical strips
//!   outside the fallback band, supercritical — with T uniform in ln T
//!   between the region's bounding temperatures (so cold liquid near the
//!   melting line and dilute vapour near the dew line are well
//!   represented);
//! - states within `10⁻¹²…10⁻¹` latent heats of the bubble and dew lines
//!   on both sides, and inside the dome;
//! - PQ / QT saturation states, PT and PU inverses of the single-phase
//!   states, states within 1e-6…1e-2 band widths either side of the
//!   critical band's edges.
//!
//! Acceptance (relative unless stated; basis in brackets):
//!
//! | quantity | tolerance | basis |
//! | --- | --- | --- |
//! | T, ρ, cp single-phase (outside the critical band) | 1e-6 | accuracy target of the backend |
//! | u single-phase, |Δu| / max(|u|, cp·T) | 1e-6 | u = h − p/ρ inherits ρ's error |
//! | μ single-phase | 1e-5 | accuracy target |
//! | k single-phase | 1e-5 for 99.9 % of states | target; HEOS's k has cusps (Olchowy–Sengers switch-off, Ammonia's T = 405.4 K singularity) that a C1 interpolant cannot follow — max reported |
//! | interpolant partials vs central differences of the interpolant | 1e-6 of the log-sensitivity scale | they must be its exact derivatives; the FD step leaves ~1e-8 |
//! | interpolant partials vs HEOS partials | 1e-4 (p99) of the log-sensitivity scale | one order of h less than values; reported |
//! | saturation (PQ, QT) T, p, ρ, h, s; in-dome T, q and v (on the dome's scale v_v − v_l) | 1e-8 | saturation curve: Hermite in ln p with knots ≤ 1.4e-2 apart and exact HEOS knot data (measured ≤ 1e-10) |
//! | PT → h, PU → h | 1e-6 of cp·T | inverse through the table's T(p, h) / u(p, h) |
//! | phase verdict | identical except within 1e-8 latent heats of the bubble/dew line | the saturation curve's interpolation error (pseudo-pure fluids: HEOS decides within 1 % of a latent heat, see `PSEUDO_PH_BAND`) |
//! | tabular results | bit-identical regardless of tile build order and thread | determinism contract |

use openflume_heos::{
    FallbackReason, Fluid, HeosState, InputPair, Param, Phase, TabularConfig, TabularFluid,
    TabularState,
};
use std::sync::Arc;

const KEY_FLUIDS: &[&str] = &[
    "Nitrogen",
    "Water",
    "ParaHydrogen",
    "Hydrogen",
    "NitrousOxide",
    "CarbonDioxide",
    "Oxygen",
    "Helium",
    "Methane",
    "R21",
    "Ammonia",
    "Air",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn log_uniform(&mut self, a: f64, b: f64) -> f64 {
        a * openflume_heos::math::pow(b / a, self.next())
    }
}

/// HEOS's lower temperature bound of single-phase states (as the table
/// uses it: melting line above its minimum pressure, else T_min).
fn t_lower(f: &Fluid, p: f64) -> f64 {
    match f.melting_line() {
        Some(m) if p > m.pmin => m.t_of_p(p).unwrap_or(f.t_min()),
        _ => f.t_min(),
    }
}

#[derive(Default)]
struct Stat {
    v: Vec<f64>,
    worst: (f64, f64, f64),
}
impl Stat {
    fn push(&mut self, e: f64, p: f64, x: f64) {
        let e = if e.is_nan() { f64::INFINITY } else { e };
        if e > self.worst.0 || self.v.is_empty() {
            self.worst = (e, p, x);
        }
        self.v.push(e);
    }
    fn max(&self) -> f64 {
        self.worst.0
    }
    fn quantile(&self, q: f64) -> f64 {
        if self.v.is_empty() {
            return 0.0;
        }
        let mut v = self.v.clone();
        v.sort_by(f64::total_cmp);
        v[((v.len() as f64 * q) as usize).min(v.len() - 1)]
    }
    fn frac_above(&self, t: f64) -> f64 {
        if self.v.is_empty() {
            return 0.0;
        }
        self.v.iter().filter(|&&e| e > t).count() as f64 / self.v.len() as f64
    }
    fn line(&self, name: &str) -> String {
        format!(
            "{name:>10}: n={:>5} max {:.2e} (p={:.4e}, {:.4}) p99 {:.2e}",
            self.v.len(),
            self.max(),
            self.worst.1,
            self.worst.2,
            self.quantile(0.99)
        )
    }
}

fn rel(a: f64, b: f64) -> f64 {
    if a == b || (a.is_nan() && b.is_nan()) {
        0.0
    } else {
        ((a - b) / b).abs()
    }
}

fn heos(f: &Arc<Fluid>) -> HeosState {
    HeosState::new(f.clone())
}

#[derive(Default)]
struct Report {
    t: Stat,
    rho: Stat,
    cp: Stat,
    u: Stat,
    mu: Stat,
    k: Stat,
    d_heos: Stat,
    d_self: Stat,
    sat: Stat,
    inv: Stat,
    phase_band: f64,
    phase_checked: usize,
    fallbacks: [usize; 5],
    single_total: usize,
}

const PH_PARTIALS: [(Param, Param, Param); 6] = [
    (Param::T, Param::P, Param::Hmass),
    (Param::T, Param::Hmass, Param::P),
    (Param::Dmass, Param::P, Param::Hmass),
    (Param::Dmass, Param::Hmass, Param::P),
    (Param::Cpmass, Param::P, Param::Hmass),
    (Param::Cpmass, Param::Hmass, Param::P),
];

fn value(s: &mut TabularState, of: Param) -> f64 {
    match of {
        Param::T => s.t(),
        Param::Dmass => s.rhomass(),
        _ => s.cpmass().unwrap(),
    }
}

/// Compare one single-phase (p, h) state.  `fd` also checks the returned
/// partials against central differences of the interpolant.
fn check_single(
    tab: &Arc<TabularFluid>,
    f: &Arc<Fluid>,
    p: f64,
    h: f64,
    rep: &mut Report,
    fd: bool,
) {
    let mut hs = heos(f);
    if hs.update(InputPair::HmassP, h, p).is_err() || hs.phase() == Phase::TwoPhase {
        return;
    }
    let mut ts = TabularState::new(tab.clone());
    rep.single_total += 1;
    if ts.update(InputPair::HmassP, h, p).is_err() {
        panic!(
            "{}: tabular update failed where HEOS succeeded at p={p}, h={h}",
            f.name()
        );
    }
    if let Some(r) = ts.last_fallback() {
        rep.fallbacks[r as usize] += 1;
        // A fallback is HEOS on a fresh state: bit-identical.
        assert_eq!(ts.t().to_bits(), hs.t().to_bits());
        assert_eq!(ts.rhomass().to_bits(), hs.rhomass().to_bits());
        return;
    }
    let t = hs.t();
    let cp = hs.cpmass().unwrap();
    rep.t.push(rel(ts.t(), t), p, t);
    rep.rho.push(rel(ts.rhomass(), hs.rhomass()), p, t);
    rep.cp.push(rel(ts.cpmass().unwrap(), cp), p, t);
    let (ut, uh) = (ts.umass().unwrap(), hs.umass().unwrap());
    rep.u.push((ut - uh).abs() / uh.abs().max(cp * t), p, t);
    if let Ok(m) = hs.viscosity() {
        rep.mu
            .push(rel(ts.viscosity().unwrap_or(f64::NAN), m), p, t);
    }
    if let Ok(k) = hs.conductivity() {
        rep.k
            .push(rel(ts.conductivity().unwrap_or(f64::NAN), k), p, t);
    }
    // Derivatives in log-sensitivity units: ∂/∂p·p/X and ∂/∂h·cp·T/X.
    for (of, wrt, c) in PH_PARTIALS {
        let x = value(&mut ts, of);
        let scale = if wrt == Param::P { p / x } else { cp * t / x };
        let a = ts.first_partial_deriv(of, wrt, c).unwrap();
        let b = hs.first_partial_deriv(of, wrt, c).unwrap();
        rep.d_heos.push(((a - b) * scale).abs(), p, t);
        if fd {
            // Central difference of the interpolant with a step small enough
            // to stay in the cell (cells are ≥ 1e-4 wide in both
            // coordinates) and large enough for rounding (~1e-16/1e-7).
            let (dp, dh) = if wrt == Param::P {
                (1e-7 * p, 0.0)
            } else {
                (0.0, 1e-7 * cp * t)
            };
            let at = |s: f64| -> Option<f64> {
                let mut q = TabularState::new(tab.clone());
                q.update(InputPair::HmassP, h + s * dh, p + s * dp).ok()?;
                q.last_fallback().is_none().then(|| value(&mut q, of))
            };
            if let (Some(hi), Some(lo)) = (at(1.0), at(-1.0)) {
                let num = (hi - lo) / (2.0 * (dp + dh));
                rep.d_self.push(((a - num) * scale).abs(), p, t);
            }
        }
    }
}

fn run_fluid(name: &str) -> Report {
    let f = Fluid::by_name(name).unwrap();
    let tab = Arc::new(TabularFluid::new(f.clone(), TabularConfig::default()).unwrap());
    let mut rep = Report::default();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ name.len() as u64);
    let (pt, pmax, tmax) = (f.p_triple(), f.p_max(), f.t_max());
    let p_s = tab.p_saturation_limit();
    let (pb_lo, pb_hi) = tab.critical_band_pressure();
    let (_, p_c3) = tab.refined_band_pressure();
    let (h_bl, h_bh) = tab.critical_band_enthalpy();
    let tsat = |p: f64| -> Option<f64> {
        let mut s = heos(&f);
        s.update(InputPair::PQ, p, 0.0).ok().map(|_| s.t())
    };
    let pt_h = |p: f64, t: f64| -> Option<f64> {
        let mut s = heos(&f);
        s.update(InputPair::PT, p, t).ok()?;
        s.hmass().ok()
    };
    let n = 250;
    let mut singles = Vec::new();
    // Single-phase, by region.
    for (k, region) in ["subtriple", "liquid", "vapour", "near", "super"]
        .iter()
        .enumerate()
    {
        for i in 0..n {
            let (p, t_lo, t_hi) = match k {
                0 => {
                    let p = rng.log_uniform(pt * 1e-3, 0.9999 * pt);
                    (p, f.t_min().max(f.t_triple()) + 2e-3, tmax)
                }
                1 | 2 => {
                    let p = rng.log_uniform(pt, p_s);
                    let Some(ts) = tsat(p) else { continue };
                    if k == 1 {
                        (p, t_lower(&f, p), ts)
                    } else {
                        (p, ts, tmax)
                    }
                }
                3 => {
                    let p = rng.log_uniform(pb_lo, p_c3);
                    (p, t_lower(&f, p), (3.0 * f.t_critical()).min(tmax))
                }
                _ => {
                    let p = rng.log_uniform(p_c3, pmax);
                    (p, t_lower(&f, p), tmax)
                }
            };
            let t = rng.log_uniform(t_lo, t_hi);
            // Below the triple pressure HEOS's PT flash refuses many fluids'
            // states; set them up by (ρ, T) instead (ideal-gas density, the
            // pressure follows) — HEOS's HmassP flash solves them.
            let (p, h) = if k == 0 {
                let mut s = heos(&f);
                let rho = p * f.molar_mass() / (f.gas_constant() * t);
                if s.update(InputPair::DmassT, rho, t).is_err() || s.p() >= 0.9999 * pt {
                    continue;
                }
                (s.p(), s.hmass().unwrap())
            } else {
                let Some(h) = pt_h(p, t) else { continue };
                (p, h)
            };
            if k == 3 && p <= pb_hi && h > h_bl && h < h_bh {
                // Inside the critical band: must fall back.
                let mut ts = TabularState::new(tab.clone());
                if ts.update(InputPair::HmassP, h, p).is_ok() {
                    assert_eq!(
                        ts.last_fallback(),
                        Some(FallbackReason::CriticalBand),
                        "{name} {region}"
                    );
                }
                continue;
            }
            check_single(&tab, &f, p, h, &mut rep, i % 5 == 0);
            singles.push((p, t, h));
        }
    }
    // Just outside the critical band (tabulated) and just inside it (HEOS).
    for i in 0..60 {
        let p = rng.log_uniform(pb_lo, pb_hi);
        let w = h_bh - h_bl;
        let d = w * openflume_heos::math::pow(10.0, -6.0 + 4.0 * rng.next());
        let h = if i % 2 == 0 { h_bl - d } else { h_bh + d };
        check_single(&tab, &f, p, h, &mut rep, i % 3 == 0);
        let inside = if i % 2 == 0 { h_bl + d } else { h_bh - d };
        let mut ts = TabularState::new(tab.clone());
        if ts.update(InputPair::HmassP, inside, p).is_ok() {
            assert_eq!(
                ts.last_fallback(),
                Some(FallbackReason::CriticalBand),
                "{name}: band interior"
            );
        }
    }
    // Near the bubble and dew lines and inside the dome.
    for i in 0..400 {
        let p = rng.log_uniform(pt, p_s);
        let mut s = heos(&f);
        if s.update(InputPair::PQ, p, 0.0).is_err() {
            continue;
        }
        let hl = s.hmass().unwrap();
        s.update(InputPair::PQ, p, 1.0).unwrap();
        let hv = s.hmass().unwrap();
        let d = (hv - hl) * openflume_heos::math::pow(10.0, -12.0 + 11.0 * rng.next());
        let h = match i % 4 {
            0 => hl - d,
            1 => hv + d,
            2 => hl + d,
            _ => hv - d,
        };
        let mut hsx = heos(&f);
        let mut ts = TabularState::new(tab.clone());
        if hsx.update(InputPair::HmassP, h, p).is_err()
            || ts.update(InputPair::HmassP, h, p).is_err()
        {
            continue;
        }
        if ts.last_fallback().is_some() {
            continue;
        }
        rep.phase_checked += 1;
        let two_h = hsx.phase() == Phase::TwoPhase;
        let two_t = ts.phase() == Phase::TwoPhase;
        if two_h != two_t {
            rep.phase_band = rep.phase_band.max(d / (hv - hl));
            continue;
        }
        if two_h {
            // In the dome ρ = 1/(v_l + q·(v_v − v_l)): near the bubble line at
            // low pressure a 1e-12 error in q moves ρ by ρ_l/ρ_v·1e-12 (2e-7
            // for Water at its triple point), and HEOS's own ρ is as
            // rounding-sensitive.  The volume is compared on the dome's
            // scale, |Δv| / (v_v − v_l), which is the error in q.
            let dv = 1.0 / (hsx.saturated_vapor_rhomolar() * hsx.molar_mass())
                - 1.0 / (hsx.saturated_liquid_rhomolar() * hsx.molar_mass());
            rep.sat.push(rel(ts.t(), hsx.t()), p, h);
            rep.sat
                .push((1.0 / ts.rhomass() - 1.0 / hsx.rhomass()).abs() / dv, p, h);
            rep.sat.push((ts.q() - hsx.q()).abs(), p, h);
        } else {
            check_single(&tab, &f, p, h, &mut rep, false);
        }
    }
    // PQ and QT.
    for _ in 0..200 {
        let p = rng.log_uniform(pt, p_s);
        let q = [0.0, 1.0, rng.next()][(rng.next() * 3.0) as usize % 3];
        let (mut a, mut b) = (heos(&f), TabularState::new(tab.clone()));
        if a.update(InputPair::PQ, p, q).is_err() || b.update(InputPair::PQ, p, q).is_err() {
            continue;
        }
        assert!(b.last_fallback().is_none(), "{name}: PQ at {p} fell back");
        for (x, y) in [(b.t(), a.t()), (b.rhomass(), a.rhomass())] {
            rep.sat.push(rel(x, y), p, q);
        }
        let hscale = a.cpmass().unwrap().abs() * a.t();
        rep.sat.push(
            (b.hmass().unwrap() - a.hmass().unwrap()).abs() / hscale,
            p,
            q,
        );
        let sscale = a.cpmass().unwrap().abs();
        rep.sat.push(
            (b.smass().unwrap() - a.smass().unwrap()).abs() / sscale,
            p,
            q,
        );
        if (q == 0.0 || q == 1.0) && f.is_pure() {
            let t = a.t();
            let (mut c, mut d) = (heos(&f), TabularState::new(tab.clone()));
            if c.update(InputPair::QT, q, t).is_ok()
                && d.update(InputPair::QT, q, t).is_ok()
                && d.last_fallback().is_none()
            {
                rep.sat.push(rel(d.p(), c.p()), p, q);
            }
        }
    }
    // PT and PU inverses.
    for &(p, t, h) in singles.iter().step_by(3).filter(|s| s.0 >= pt) {
        let mut a = TabularState::new(tab.clone());
        let mut hs = heos(&f);
        if hs.update(InputPair::HmassP, h, p).is_err() {
            continue;
        }
        let scale = hs.cpmass().unwrap() * hs.t();
        if a.update(InputPair::PT, p, t).is_ok() && a.last_fallback().is_none() {
            rep.inv.push((a.hmass().unwrap() - h).abs() / scale, p, t);
        }
        let u = hs.umass().unwrap();
        if a.update(InputPair::PUmass, p, u).is_ok() && a.last_fallback().is_none() {
            rep.inv.push((a.hmass().unwrap() - h).abs() / scale, p, t);
        }
    }
    // Determinism: a second table set, built from the same states queried
    // in reverse order on another thread, gives the same bits.
    let probe: Vec<(f64, f64)> = singles.iter().step_by(7).map(|&(p, _, h)| (p, h)).collect();
    let read = |tab: &Arc<TabularFluid>, pts: &[(f64, f64)]| -> Vec<[u64; 5]> {
        pts.iter()
            .map(|&(p, h)| {
                let mut s = TabularState::new(tab.clone());
                if s.update(InputPair::HmassP, h, p).is_err() {
                    return [0; 5];
                }
                [
                    s.t().to_bits(),
                    s.rhomass().to_bits(),
                    s.cpmass().map(f64::to_bits).unwrap_or(0),
                    s.viscosity().map(f64::to_bits).unwrap_or(0),
                    s.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)
                        .map(f64::to_bits)
                        .unwrap_or(0),
                ]
            })
            .collect()
    };
    let a = read(&tab, &probe);
    let tab2 = Arc::new(TabularFluid::new(f.clone(), TabularConfig::default()).unwrap());
    let rev: Vec<(f64, f64)> = probe.iter().rev().copied().collect();
    let tab2c = tab2.clone();
    let mut b = std::thread::spawn(move || {
        let s = rev;
        let out: Vec<[u64; 5]> = s
            .iter()
            .map(|&(p, h)| {
                let mut st = TabularState::new(tab2c.clone());
                if st.update(InputPair::HmassP, h, p).is_err() {
                    return [0; 5];
                }
                [
                    st.t().to_bits(),
                    st.rhomass().to_bits(),
                    st.cpmass().map(f64::to_bits).unwrap_or(0),
                    st.viscosity().map(f64::to_bits).unwrap_or(0),
                    st.first_partial_deriv(Param::Dmass, Param::P, Param::Hmass)
                        .map(f64::to_bits)
                        .unwrap_or(0),
                ]
            })
            .collect();
        out
    })
    .join()
    .unwrap();
    b.reverse();
    assert_eq!(a, b, "{name}: results depend on tile build order / thread");

    let st = tab.stats();
    println!(
        "{name}: tiles {}/{} ({:.1} MB), cells checked {} rejected {} (+{} transport-only), single-phase states {} fallbacks {:?}, phase checked {} band {:.1e}",
        st.tiles_built,
        st.tiles_total,
        st.bytes as f64 / 1e6,
        st.cells_checked,
        st.cells_rejected,
        st.cells_transport_rejected,
        rep.single_total,
        rep.fallbacks,
        rep.phase_checked,
        rep.phase_band
    );
    for (s, nm) in [
        (&rep.t, "T"),
        (&rep.rho, "rho"),
        (&rep.cp, "cp"),
        (&rep.u, "u"),
        (&rep.mu, "mu"),
        (&rep.k, "k"),
        (&rep.d_self, "d/self"),
        (&rep.d_heos, "d/HEOS"),
        (&rep.sat, "sat/2ph"),
        (&rep.inv, "PT/PU h"),
    ] {
        println!("  {}", s.line(nm));
    }
    rep
}

fn check(name: &str) {
    let r = run_fluid(name);
    assert!(r.t.max() <= 1e-6, "{name}: T {}", r.t.line("T"));
    assert!(r.rho.max() <= 1e-6, "{name}: rho {}", r.rho.line("rho"));
    assert!(r.cp.max() <= 1e-6, "{name}: cp {}", r.cp.line("cp"));
    assert!(r.u.max() <= 1e-6, "{name}: u {}", r.u.line("u"));
    assert!(r.mu.max() <= 1e-5, "{name}: mu {}", r.mu.line("mu"));
    assert!(r.k.frac_above(1e-5) <= 1e-3, "{name}: k {}", r.k.line("k"));
    assert!(
        r.d_self.max() <= 1e-6,
        "{name}: {}",
        r.d_self.line("d/self")
    );
    assert!(
        r.d_heos.quantile(0.99) <= 1e-4,
        "{name}: {}",
        r.d_heos.line("d/HEOS")
    );
    assert!(r.sat.max() <= 1e-8, "{name}: {}", r.sat.line("sat/2ph"));
    assert!(r.inv.max() <= 1e-6, "{name}: {}", r.inv.line("PT/PU h"));
    assert!(
        r.phase_band <= 1e-8,
        "{name}: phase verdicts differ {:.1e} latent heats from the dome",
        r.phase_band
    );
}

macro_rules! key_fluid {
    ($($test:ident => $name:literal),* $(,)?) => {
        $(#[test] fn $test() { check($name); })*
        #[test]
        fn key_fluid_list_is_complete() {
            assert_eq!([$($name),*].as_slice(), KEY_FLUIDS);
        }
    };
}

key_fluid! {
    nitrogen => "Nitrogen",
    water => "Water",
    parahydrogen => "ParaHydrogen",
    hydrogen => "Hydrogen",
    nitrous_oxide => "NitrousOxide",
    carbon_dioxide => "CarbonDioxide",
    oxygen => "Oxygen",
    helium => "Helium",
    methane => "Methane",
    r21 => "R21",
    ammonia => "Ammonia",
    air => "Air",
}
