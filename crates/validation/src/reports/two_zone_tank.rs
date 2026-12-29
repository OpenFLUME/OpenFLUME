//! Two-zone tank report: SINDA/FLUINT Sample Problem F with a native tank,
//! the K-Site self-pressurization tests, the pressurant bounds of Van
//! Dresar & Haberbusch and N₂O blowdowns of Zimmerman
//! (`crate::two_zone_tank`).

use super::jsfmt::{exponential, fixed};
use super::models;
use super::{Ctx, join, max_of, pct, render};
use crate::error::{Error, Result};
use crate::tank_self_pressurization::{HASAN_TANK, hasan_cases};
use crate::two_zone_tank::{
    KSITE_H_EQUILIBRIUM, KSITE_STEPS, SAMPLE_F_DECK, SAMPLE_F_EMULATION, SAMPLE_F_NATIVE,
    VD_H_EQUILIBRIUM, VD_P1, VD_P2, VD_T_IN, VD_VOLUME, VanDresarBound, VanDresarCase,
    ZIMMERMAN_FILL_MIN, ZIMMERMAN_STEPS, equilibrium_final_fill, ksite_geometry, ksite_wetted_area,
    sample_f_emulation, sample_f_native, solve_ksite, solve_van_dresar, solve_zimmerman,
    van_dresar_cases, zimmerman_tests,
};

const T0: &str = include_str!("templates/two-zone-tank-validation-report/t0.tmpl");

/// Sample F gates: the emulation's agreement with the deck (2 %) and the
/// native tank against the emulation (1 %), design §2.7.
const SAMPLE_F_DECK_BAR: f64 = 0.02;
const SAMPLE_F_EMULATION_BAR: f64 = 0.01;
/// The equilibrium bound of the K-Site runs against the analytic
/// homogeneous rate: 1e-3 relative (design §2.7).
const KSITE_BAR: f64 = 1e-3;
/// The Van Dresar bounds: 0.5 % in pressurant mass (design §2.7).
const VD_BAR: f64 = 5e-3;

fn kpa_hr(pa_per_s: f64) -> f64 {
    pa_per_s * 3.6
}

/// `exponential` with the reports' Unicode minus on the mantissa.
fn sexp(x: f64, d: usize) -> String {
    let s = exponential(x.abs(), d);
    if x < 0.0 { format!("−{s}") } else { s }
}

fn verdict(ok: bool) -> String {
    if ok { "pass".into() } else { "finding".into() }
}

fn require(ok: bool, what: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Network(format!(
            "two-zone tank report: {what} did not converge"
        )))
    }
}

pub fn generate(ctx: &Ctx) -> Result<()> {
    ctx.log("Generating two-zone tank report…");
    let solve = |cfg: &openflume_core::schema::NetworkConfig| ctx.solve_transient(cfg);

    // 1. Sample F.
    let native_res = solve(&models::example(SAMPLE_F_NATIVE)?)?;
    require(native_res.converged, "Sample F (native tank)")?;
    let emu_res = solve(&models::example(SAMPLE_F_EMULATION)?)?;
    require(emu_res.converged, "Sample F (emulation)")?;
    let native = sample_f_native(&native_res)?;
    let emu = sample_f_emulation(&emu_res)?;
    let labels = [
        ("Fill fraction", "fill", "", 3),
        ("Tank pressure", "pressure", "psia", 2),
        ("Vapor temperature", "vapor temperature", "R", 2),
        ("Liquid temperature", "liquid temperature", "R", 2),
        ("TVS vent flow", "TVS flow", "lbm/hr", 4),
    ];
    let (d, e, n) = (SAMPLE_F_DECK.values(), emu.values(), native.values());
    let mut f_rows = Vec::new();
    let mut deck_fail = Vec::new();
    let mut deck_pass = Vec::new();
    let mut emu_fail = Vec::new();
    for (i, (q, name, unit, dg)) in labels.iter().enumerate() {
        let vd = n[i] / d[i] - 1.0;
        let ve = n[i] / e[i] - 1.0;
        let ok_d = vd.abs() <= SAMPLE_F_DECK_BAR;
        let ok_e = ve.abs() <= SAMPLE_F_EMULATION_BAR;
        if ok_d {
            deck_pass.push(name.to_string());
        } else {
            deck_fail.push(format!("{name} ({})", pct(vd, 2)));
        }
        if !ok_e {
            emu_fail.push(format!("{name} ({})", pct(ve, 2)));
        }
        let u = |x: f64| format!("{} {unit}", fixed(x, *dg)).trim().to_string();
        f_rows.push(format!(
            "| {q} | {} | {} | {} | {} | {} | {} | {} |",
            u(d[i]),
            u(e[i]),
            u(n[i]),
            pct(vd, 2),
            verdict(ok_d),
            pct(ve, 2),
            verdict(ok_e),
        ));
        ctx.log(format!(
            "  Sample F {q}: deck {}, emulation {}, native {} ({} vs deck, {} vs emulation)",
            fixed(d[i], *dg),
            fixed(e[i], *dg),
            fixed(n[i], *dg),
            pct(vd, 2),
            pct(ve, 2)
        ));
    }
    let list = |v: &[String]| {
        if v.is_empty() {
            "none".to_string()
        } else {
            join(v.iter(), ", ")
        }
    };

    // 2. K-Site.
    let g = ksite_geometry();
    let h_low = KSITE_H_EQUILIBRIUM / 10.0;
    let mut k_rows = Vec::new();
    let mut k_eq_err = Vec::new();
    let mut k_eq_err_low = Vec::new();
    let mut k_inside = true;
    let mut k_ratio_eq = Vec::new();
    let mut k_ratio_zero = Vec::new();
    let mut k_fill_end = Vec::new();
    let mut k_leak: f64 = 0.0;
    let mut k_dt: f64 = 0.0;
    for c in hasan_cases()? {
        let eq = solve_ksite(&solve, &c, KSITE_H_EQUILIBRIUM, KSITE_STEPS)?;
        let eq_low = solve_ksite(&solve, &c, h_low, KSITE_STEPS)?;
        let zero = solve_ksite(&solve, &c, 0.0, KSITE_STEPS)?;
        let zero_half = solve_ksite(&solve, &c, 0.0, KSITE_STEPS / 2)?;
        k_dt = k_dt.max((zero_half.rate / zero.rate - 1.0).abs());
        for r in [&eq, &eq_low, &zero, &zero_half] {
            require(r.converged, "a K-Site run")?;
            k_leak = k_leak.max(r.valve_leak);
        }
        let m = c.measured_steady_boiloff;
        k_eq_err.push((eq.rate / eq.analytic - 1.0).abs());
        k_eq_err_low.push((eq_low.rate / eq.analytic - 1.0).abs());
        k_inside &= eq.rate < m && m < zero.rate;
        k_ratio_eq.push(m / eq.rate);
        k_ratio_zero.push(m / zero.rate);
        k_fill_end.push(eq.fill_end);
        ctx.log(format!(
            "  K-Site q = {} W/m²: measured {} kPa/h, h = 0 {}, h = {} {}, analytic {}",
            fixed(c.heat_flux, 2),
            fixed(kpa_hr(m), 3),
            fixed(kpa_hr(zero.rate), 3),
            exponential(KSITE_H_EQUILIBRIUM, 0),
            fixed(kpa_hr(eq.rate), 4),
            fixed(kpa_hr(eq.analytic), 4)
        ));
        k_rows.push(format!(
            "| {} | {}–{} | {} | {} | {} | {} | {} | {} | {} |",
            fixed(c.heat_flux, 2),
            fixed(c.p_low / 1e3, 0),
            fixed(c.p_high / 1e3, 0),
            fixed(kpa_hr(m), 3),
            fixed(kpa_hr(eq.analytic), 4),
            fixed(kpa_hr(eq.rate), 4),
            fixed(kpa_hr(zero.rate), 2),
            fixed(m / eq.rate, 2),
            fixed(m / zero.rate, 3),
            fixed(zero.ullage_temperature - zero.surface_temperature, 2),
        ));
    }
    let k_eq_worst = max_of(&k_eq_err);
    let fill_end_max = max_of(&k_fill_end);
    let wet_end = ksite_wetted_area(fill_end_max);

    // 3. Van Dresar & Haberbusch.
    let mut vd_eq_rows = Vec::new();
    let mut vd_id_rows = Vec::new();
    let mut vd_eq_worst: f64 = 0.0;
    let mut vd_eq_low_worst: f64 = 0.0;
    let mut vd_mixed_worst: f64 = 0.0;
    let mut vd_closure: f64 = 0.0;
    let mut vd_id_fail = Vec::new();
    for (b, c) in van_dresar_cases()? {
        match b {
            VanDresarBound::Equilibrium => {
                let r = solve_van_dresar(&solve, &c, VD_H_EQUILIBRIUM)?;
                let lo = solve_van_dresar(&solve, &c, VD_H_EQUILIBRIUM / 10.0)?;
                require(r.converged && lo.converged, "a Van Dresar equilibrium run")?;
                let dev = r.pressurant / r.bound - 1.0;
                let dev_lo = lo.pressurant / lo.bound - 1.0;
                vd_eq_worst = vd_eq_worst.max(dev.abs());
                vd_eq_low_worst = vd_eq_low_worst.max(dev_lo.abs());
                vd_closure = vd_closure.max((r.closure / r.pressurant).abs());
                ctx.log(format!(
                    "  Van Dresar equilibrium, {}: model {} kg, Eqs. 3–5 {} kg ({})",
                    c.label,
                    fixed(r.pressurant, 4),
                    fixed(r.bound, 4),
                    exponential(dev, 2)
                ));
                vd_eq_rows.push(format!(
                    "| {} | {} | {} | {} | {} | {} | {} | {} |",
                    c.label,
                    fixed(r.expelled, 1),
                    fixed(r.p_end / 1e3, 2),
                    fixed(r.f2, 4),
                    fixed(r.pressurant, 4),
                    fixed(r.bound, 4),
                    pct(dev, 3),
                    pct(dev_lo, 2),
                ));
            }
            VanDresarBound::Ideal => {
                let r = solve_van_dresar(&solve, &c, 0.0)?;
                require(r.converged, "a Van Dresar ideal run")?;
                let dev = r.pressurant / r.bound - 1.0;
                let dev_mixed = r.pressurant / r.mixed - 1.0;
                vd_mixed_worst = vd_mixed_worst.max(dev_mixed.abs());
                vd_closure = vd_closure.max((r.closure / r.pressurant).abs());
                let in_range = c.f1 >= 0.95;
                let ok = dev.abs() <= VD_BAR;
                if in_range && !ok {
                    vd_id_fail.push(format!("F1 = {}", fixed(c.f1, 2)));
                }
                ctx.log(format!(
                    "  Van Dresar ideal, {}: model {} kg, Eq. 1 {} kg ({}), mixed {} kg",
                    c.label,
                    fixed(r.pressurant, 4),
                    fixed(r.bound, 4),
                    exponential(dev, 2),
                    fixed(r.mixed, 4)
                ));
                vd_id_rows.push(format!(
                    "| {} | {} | {} | {} | {} | {} | {} | {} |",
                    c.label,
                    fixed(r.f2, 4),
                    fixed(r.pressurant, 4),
                    fixed(r.bound, 4),
                    pct(dev, 2),
                    if in_range {
                        verdict(ok)
                    } else {
                        "outside F1 ≥ 0.95".into()
                    },
                    fixed(r.mixed, 4),
                    sexp(dev_mixed, 1),
                ));
            }
        }
    }

    let f95 = {
        let c95 = VanDresarCase {
            label: "",
            volume: VD_VOLUME,
            f1: 0.95,
            expelled: 0.0,
            p1: VD_P1,
            p2: VD_P2,
            t_in: VD_T_IN,
        };
        equilibrium_final_fill(&c95, VD_P2)?
    };

    // 4. Zimmerman.
    let mut z_rows = Vec::new();
    let mut z_h_spread: f64 = 0.0;
    let mut z_dt_spread: f64 = 0.0;
    let mut z_ratio = Vec::new();
    let mut z_psat: f64 = 0.0;
    for t in zimmerman_tests()? {
        let r = solve_zimmerman(&solve, &t, 0.0, ZIMMERMAN_STEPS)?;
        let rh = solve_zimmerman(&solve, &t, KSITE_H_EQUILIBRIUM, ZIMMERMAN_STEPS)?;
        let rdt = solve_zimmerman(&solve, &t, 0.0, ZIMMERMAN_STEPS / 2)?;
        for x in [&r, &rh, &rdt] {
            require(x.converged, "a Zimmerman run up to the liquid run-out")?;
        }
        z_h_spread = z_h_spread.max((rh.p_lro / r.p_lro - 1.0).abs());
        z_dt_spread = z_dt_spread.max((rdt.p_lro / r.p_lro - 1.0).abs());
        z_ratio.push(t.p_lro / r.p_lro);
        z_psat = z_psat.max((t.p_initial / r.p_sat_initial - 1.0).abs());
        ctx.log(format!(
            "  Zimmerman test {}: P_LRO measured {} MPa, equilibrium {} MPa",
            t.test,
            fixed(t.p_lro / 1e6, 3),
            fixed(r.p_lro / 1e6, 3)
        ));
        z_rows.push(format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            t.test,
            t.vessel,
            fixed(t.orifice_mm, 4),
            fixed(100.0 * t.fill, 1),
            fixed(t.t_initial - 273.15, 2),
            fixed(t.p_initial / 1e6, 3),
            fixed(r.p_sat_initial / 1e6, 3),
            fixed(t.p_lro / 1e6, 3),
            fixed(r.p_lro / 1e6, 3),
            pct(r.p_lro / t.p_lro - 1.0, 1),
        ));
    }
    let zero_over_meas: Vec<f64> = k_ratio_zero.iter().map(|x| 1.0 / x).collect();
    let z_err: Vec<f64> = z_ratio.iter().map(|x| 1.0 / x - 1.0).collect();

    let slots = vec![
        join(f_rows.iter(), "\n"),
        pct(SAMPLE_F_DECK_BAR, 0).replace('+', ""),
        pct(SAMPLE_F_EMULATION_BAR, 0).replace('+', ""),
        list(&deck_fail),
        list(&emu_fail),
        fixed(HASAN_TANK.volume, 2),
        fixed(g.stated_volume, 2),
        fixed(g.scale, 4),
        fixed(2.0 * g.a, 4),
        fixed(g.area, 2),
        fixed(g.wetted_area, 2),
        fixed(100.0 * HASAN_TANK.liquid_volume_fraction, 1),
        fixed(100.0 * fill_end_max, 2),
        pct(wet_end / g.wetted_area - 1.0, 2),
        exponential(KSITE_H_EQUILIBRIUM, 0),
        exponential(h_low, 0),
        exponential(k_eq_worst, 1),
        exponential(KSITE_BAR, 0),
        verdict(k_eq_worst <= KSITE_BAR),
        exponential(max_of(&k_eq_err_low), 1),
        join(k_rows.iter(), "\n"),
        join(k_ratio_eq.iter().map(|x| fixed(*x, 2)), ", "),
        join(k_ratio_zero.iter().map(|x| fixed(*x, 3)), ", "),
        if k_inside {
            "At all three heat fluxes the measured rate lies between the two bounds.".into()
        } else {
            "The measured rate lies outside the two bounds at one or more heat fluxes.".into()
        },
        exponential(k_leak, 1),
        fixed(VD_VOLUME, 2),
        fixed(VD_P1 / 1e3, 0),
        fixed(VD_T_IN, 0),
        exponential(VD_H_EQUILIBRIUM, 0),
        exponential(VD_H_EQUILIBRIUM / 10.0, 0),
        join(vd_eq_rows.iter(), "\n"),
        pct(vd_eq_worst, 3).replace('+', ""),
        pct(VD_BAR, 1).replace('+', ""),
        verdict(vd_eq_worst <= VD_BAR),
        join(vd_id_rows.iter(), "\n"),
        list(&vd_id_fail),
        exponential(vd_mixed_worst, 0),
        exponential(vd_closure, 0),
        pct(vd_eq_low_worst, 2).replace('+', ""),
        join(z_rows.iter(), "\n"),
        ZIMMERMAN_STEPS.to_string(),
        if z_h_spread == 0.0 {
            "0".to_string()
        } else {
            exponential(z_h_spread, 0)
        },
        exponential(z_dt_spread, 0),
        fixed(100.0 * ZIMMERMAN_FILL_MIN, 1),
        pct(super::min_of(&z_err), 1),
        pct(max_of(&z_err), 1),
        fixed(super::min_of(&zero_over_meas), 1),
        fixed(max_of(&zero_over_meas), 1),
        pct(z_psat, 1).replace('+', ""),
        join(deck_pass.iter(), ", "),
        fixed(VD_P2 / 1e3, 0),
        fixed(f95, 4),
        KSITE_STEPS.to_string(),
        exponential(k_dt, 0),
    ];
    ctx.write_report("two-zone-tank-report.md", &render(T0, &slots))
}
