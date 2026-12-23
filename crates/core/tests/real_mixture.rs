//! Verification of the Dalton (partial-density) real-fluid mixture,
//! `openflume_core::fluids::real_mixture`.
//!
//! Every check states its reference, tolerance and units.  The references
//! are closed forms (ideal gas, Dalton's law, Wilke's rule), the pure HEOS
//! fluid the mixture reduces to, and finite differences of the same model.

use std::sync::Arc;

use openflume_core::dual::Dual;
use openflume_core::fluids::{
    DaltonMixture, FluidModel, MixingRule, MixtureError, MixtureFlashInput, MixtureState, RealFluid,
};
use openflume_core::fluids::{FluidError, FluidModelExt, FluidPhase};
use openflume_heos::{HeosState, InputPair};

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

fn mix(names: &[&str]) -> DaltonMixture {
    DaltonMixture::new(names).unwrap()
}

/// A state used across the checks: (label, components, ρ [kg/m³], T [K], Y).
type Case = (&'static str, [&'static str; 2], f64, f64, [f64; 2]);

/// The fog states put the condensable inside its dome at its partial density.
fn states() -> Vec<Case> {
    vec![
        (
            "He+N2 300 K ~50 bar",
            ["Helium", "Nitrogen"],
            32.13,
            300.0,
            [0.125, 0.875],
        ),
        (
            "He+N2 300 K ~200 bar",
            ["Helium", "Nitrogen"],
            127.0,
            300.0,
            [0.12, 0.88],
        ),
        (
            "He+N2O 293 K ~59 bar",
            ["Helium", "NitrousOxide"],
            155.9,
            293.0,
            [0.0095, 0.9905],
        ),
        (
            "He+N2O 293 K, N2O fog",
            ["Helium", "NitrousOxide"],
            400.0,
            293.0,
            [0.004, 0.996],
        ),
        (
            "He+O2 95 K ~3.6 bar",
            ["Helium", "Oxygen"],
            3.98,
            95.0,
            [0.27, 0.73],
        ),
        (
            "He+O2 95 K, O2 fog",
            ["Helium", "Oxygen"],
            20.0,
            95.0,
            [0.05, 0.95],
        ),
        (
            "He+pH2 25 K ~2 bar",
            ["Helium", "ParaHydrogen"],
            1.6,
            25.0,
            [0.6, 0.4],
        ),
    ]
}

#[test]
fn mixing_rule_is_a_closed_set() {
    for r in MixingRule::ALL {
        assert_eq!(MixingRule::parse(r.as_str()), Some(*r));
    }
    assert_eq!(MixingRule::parse("amagat"), None);
}

/// Pure limit at (ρ, T): Y = unit vector gives the component's own HEOS
/// state, bit for bit (same calls; reference: `HeosState` `DmassT`).
#[test]
fn single_component_rho_t_state_is_bit_identical_to_the_pure_fluid() {
    let m = mix(&["Helium", "NitrousOxide"]);
    for (rho, t) in [
        (155.9, 293.0),
        (400.0, 293.0),
        (800.0, 280.0),
        (20.0, 320.0),
    ] {
        let st = m.state_rho_t(rho, t, &[0.0, 1.0], true).unwrap();
        let mut s = HeosState::by_name("NitrousOxide").unwrap();
        s.update(InputPair::DmassT, rho, t).unwrap();
        assert_eq!(st.p.to_bits(), s.p().to_bits(), "p at {rho}, {t}");
        assert_eq!(
            st.h.to_bits(),
            s.hmass().unwrap().to_bits(),
            "h at {rho}, {t}"
        );
        assert_eq!(
            st.u.to_bits(),
            s.umass().unwrap().to_bits(),
            "u at {rho}, {t}"
        );
        assert_eq!(
            st.s.to_bits(),
            s.smass().unwrap().to_bits(),
            "s at {rho}, {t}"
        );
        let mu = m.transport(&st).mu.unwrap();
        assert!(mu.is_finite() && mu > 0.0, "mu at {rho}, {t}");
        if st.components[1].unwrap().quality.is_none() {
            assert_eq!(st.cv.to_bits(), s.cvmass().unwrap().to_bits());
            assert_eq!(mu.to_bits(), s.viscosity().unwrap().to_bits());
        }
    }
}

/// Pure limit of the (P, h) flash against the pure real fluid's own (P, h)
/// flash (`RealFluid`, HEOS), single phase and in the dome: 1e-9 relative in
/// T and ρ (two different solvers, each converged far below that).
#[test]
fn single_component_ph_flash_matches_the_pure_real_fluid() {
    let m = mix(&["Helium", "NitrousOxide"]);
    let pure = RealFluid::new("NitrousOxide").unwrap();
    // Vapor, near-saturated vapor, dome (x = 0.3), compressed liquid.
    for (p, t, q) in [
        (3.0e6, 300.0, None),
        (5.0e6, 293.0, None),
        (4.0e6, 0.0, Some(0.3)),
        (6.0e6, 280.0, None),
    ] {
        let h = match q {
            Some(q) => pure.enthalpy_pq(p, q).unwrap(),
            None => pure.state_pt(p, t).unwrap().h,
        };
        let r = pure.state_ph(p, h).unwrap();
        let st = m.state_ph(p, h, &[0.0, 1.0], None, false).unwrap();
        assert!(rel(st.t, r.t) < 1e-9, "T {} vs {} at P {p}", st.t, r.t);
        assert!(
            rel(st.rho, r.rho) < 1e-9,
            "ρ {} vs {} at P {p}",
            st.rho,
            r.rho
        );
    }
}

/// Ideal-gas limit, He–N₂ at 1 kPa and 300 K: ρ = P M_mix/(R T) and
/// h = Σ Y_k h_k(T) with the pure components at the same T and pressure.
/// Tolerance 1e-5 relative: the real-gas departure at 1 kPa is about 1e-6.
#[test]
fn ideal_gas_limit_of_he_n2() {
    let m = mix(&["Helium", "Nitrogen"]);
    let y = [0.3, 0.7];
    let (p, t) = (1.0e3, 300.0);
    let st = m.state_pt(p, t, &y, false).unwrap();
    let mm = m.molar_masses();
    let r = |n: &str| HeosState::by_name(n).unwrap().gas_constant();
    let r_mix = r("Helium") * y[0] / mm[0] + r("Nitrogen") * y[1] / mm[1];
    assert!(rel(st.rho, p / (r_mix * t)) < 1e-5);
    // Pure components at T and their ideal-gas density at P.  (A Helium PT
    // flash below 12.5 kPa is refused by the melting-line check of HEOS.)
    let mut h = 0.0;
    for ((name, yk), mk) in ["Helium", "Nitrogen"].iter().zip(y).zip(&mm) {
        let mut s = HeosState::by_name(name).unwrap();
        s.update(InputPair::DmassT, p * mk / (r(name) * t), t)
            .unwrap();
        h += yk * s.hmass().unwrap();
    }
    assert!(rel(st.h, h) < 1e-5);
    // c_p − c_v = R_mix in the ideal-gas limit.
    assert!(rel(st.cp.unwrap() - st.cv, r_mix) < 1e-5);
}

/// Dalton's law: the mixture built from partial pressures has those partial
/// pressures and their sum as its pressure (1e-10 relative, Pa), and the
/// densities measured for the design's Dalton column (HEOS, printed to four
/// digits, so ±0.05 kg/m³).
#[test]
fn dalton_partial_pressures() {
    // (components, partial pressures [Pa], T [K], ρ printed [kg/m³], half a
    // unit of its last printed digit [kg/m³]).
    for (names, pk, t, rho_ref, half_digit) in [
        (["Helium", "Nitrogen"], [2.5e6, 2.5e6], 300.0, 32.13, 0.005),
        (
            ["Helium", "NitrousOxide"],
            [0.9e6, 5.0e6],
            293.0,
            155.9,
            0.05,
        ),
        (["Helium", "Oxygen"], [3.0e5, 0.6e5], 95.0, 3.98, 0.005),
    ] {
        let m = mix(&names);
        let (rho, y) = m.from_partial_pressures(&pk, t).unwrap();
        assert!(
            (rho - rho_ref).abs() <= half_digit,
            "{names:?}: ρ {rho} vs {rho_ref}"
        );
        let st = m.state_rho_t(rho, t, &y, false).unwrap();
        for (a, b) in st.partial_pressures().iter().zip(pk) {
            assert!(rel(*a, b) < 1e-10, "{names:?}: p_k {a} vs {b}");
        }
        assert!(rel(st.p, pk[0] + pk[1]) < 1e-10);
        let back = m.state_pt(st.p, t, &y, false).unwrap();
        assert!(rel(back.rho, rho) < 1e-10);
    }
}

/// A partial pressure above the vapor pressure is a compressed liquid, not a
/// Dalton component: N₂O at 293 K has p_sat ≈ 5.06 MPa.
#[test]
fn partial_pressure_above_vapor_pressure_is_refused() {
    let m = mix(&["Helium", "NitrousOxide"]);
    assert!(m.from_partial_pressures(&[1e6, 6e6], 293.0).is_err());
}

fn fd<F: Fn(f64) -> f64>(f: F, x: f64, h: f64) -> f64 {
    (f(x + h) - f(x - h)) / (2.0 * h)
}

fn check(label: &str, what: &str, analytic: f64, numeric: f64, scale: f64, tol: f64) {
    let err = (analytic - numeric).abs() / scale.abs();
    assert!(
        err < tol,
        "{label}: {what} analytic {analytic:e} vs FD {numeric:e} (err {err:e} of scale {scale:e})"
    );
}

/// (ρ, T, Y) partials against central differences of the same model (step
/// 1e-6 relative): 1e-7 relative of the derivative's natural scale (for
/// (∂p/∂ρ) that is P/ρ, for (∂h/∂T) it is c_v, and so on), in single phase
/// and with a fogged component.
#[test]
fn rho_t_y_partials_match_finite_differences() {
    for (label, names, rho, t, y) in states() {
        let m = mix(&names);
        let st = m.state_rho_t(rho, t, &y, false).unwrap();
        let fog = st.condensate_fractions().iter().any(Option::is_some);
        assert_eq!(fog, label.contains("fog"), "{label}: fog state as labeled");
        let at = |r: f64, tt: f64, yy: [f64; 2]| m.state_rho_t(r, tt, &yy, false).unwrap();
        let (hr, ht) = (1e-6 * rho, 1e-6 * t);
        let p_scale = st.p;
        let e_scale = st.p / st.rho + st.cv * t;
        check(
            label,
            "dp/dρ",
            st.dp_drho,
            fd(|r| at(r, t, y).p, rho, hr),
            p_scale / rho,
            1e-7,
        );
        check(
            label,
            "dp/dT",
            st.dp_dt,
            fd(|x| at(rho, x, y).p, t, ht),
            p_scale / t,
            1e-7,
        );
        check(
            label,
            "dh/dρ",
            st.dh_drho,
            fd(|r| at(r, t, y).h, rho, hr),
            e_scale / rho,
            1e-7,
        );
        check(
            label,
            "dh/dT",
            st.dh_dt,
            fd(|x| at(rho, x, y).h, t, ht),
            e_scale / t,
            1e-7,
        );
        check(
            label,
            "cv",
            st.cv,
            fd(|x| at(rho, x, y).u, t, ht),
            e_scale / t,
            1e-7,
        );
        check(
            label,
            "du/dρ",
            st.du_drho(),
            fd(|r| at(r, t, y).u, rho, hr),
            e_scale / rho,
            1e-7,
        );
        check(
            label,
            "ds/dρ",
            st.ds_drho(),
            fd(|r| at(r, t, y).s, rho, hr),
            e_scale / (t * rho),
            1e-7,
        );
        for k in 0..2 {
            let hy = 1e-6 * y[k];
            let shift = |d: f64| {
                let mut yy = y;
                yy[k] += d;
                yy
            };
            check(
                label,
                "dp/dY",
                st.dp_dy[k],
                fd(|d| at(rho, t, shift(d)).p, 0.0, hy),
                p_scale / y[k],
                1e-7,
            );
            check(
                label,
                "dh/dY",
                st.dh_dy[k],
                fd(|d| at(rho, t, shift(d)).h, 0.0, hy),
                e_scale / y[k],
                1e-7,
            );
            check(
                label,
                "du/dY",
                st.du_dy[k],
                fd(|d| at(rho, t, shift(d)).u, 0.0, hy),
                e_scale / y[k],
                1e-7,
            );
        }
    }
}

/// Thermodynamic consistency of the one Helmholtz function, against finite
/// differences of quantities the model computes independently (HEOS h, u, s
/// and the flashes), 1e-7 relative unless stated:
/// * h = u + p/ρ (1e-12 relative, J/kg);
/// * (∂h/∂T)_ρ = T (∂s/∂T)_ρ + (∂p/∂T)_ρ/ρ from dh = T ds + dp/ρ;
/// * c_p = (∂h/∂T)_P,Y from FD of the (P, T) state;
/// * a² = (∂p/∂ρ)_s,Y from FD of the (P, s) flash (1e-6: the flash
///   converges to 1e-13 and the step is 1e-5 relative).
#[test]
fn thermodynamic_consistency_identities() {
    for (label, names, rho, t, y) in states() {
        let m = mix(&names);
        let st = m.state_rho_t(rho, t, &y, false).unwrap();
        assert!(
            rel(st.u + st.p / st.rho, st.h) < 1e-12,
            "{label}: h = u + p/ρ"
        );
        let ht = 1e-6 * t;
        let ds_dt = fd(|x| m.state_rho_t(rho, x, &y, false).unwrap().s, t, ht);
        let e_scale = st.p / st.rho + st.cv * t;
        check(
            label,
            "Gibbs dh",
            st.dh_dt,
            t * ds_dt + st.dp_dt / rho,
            e_scale / t,
            1e-7,
        );
        if let Some(cp) = st.cp {
            let dh_dt_p = fd(|x| m.state_pt(st.p, x, &y, false).unwrap().h, t, ht);
            check(label, "cp", cp, dh_dt_p, cp, 1e-6);
        }
        let a = st.sound_speed.unwrap();
        let dp = 1e-5 * st.p;
        let rp = m.state_ps(st.p + dp, st.s, &y).unwrap().rho;
        let rm = m.state_ps(st.p - dp, st.s, &y).unwrap().rho;
        check(label, "a²", a * a, 2.0 * dp / (rp - rm), a * a, 1e-6);
    }
}

/// Flash round trip (ρ, T) → (P, h) → (ρ, T) and (P, u), (P, s) likewise,
/// from the default seed, across single-phase and fog states of N₂O and O₂:
/// 1e-10 relative in P and 1e-6 J/kg in h (reference: the state itself).
#[test]
fn flash_round_trips() {
    for (label, names, rho, t, y) in states() {
        let m = mix(&names);
        let st = m.state_rho_t(rho, t, &y, false).unwrap();
        for input in [
            MixtureFlashInput::Enthalpy,
            MixtureFlashInput::InternalEnergy,
            MixtureFlashInput::Entropy,
            MixtureFlashInput::Temperature,
        ] {
            let target = match input {
                MixtureFlashInput::Enthalpy => st.h,
                MixtureFlashInput::InternalEnergy => st.u,
                MixtureFlashInput::Entropy => st.s,
                MixtureFlashInput::Temperature => st.t,
            };
            let back = m
                .flash(st.p, input, target, &y, None, false)
                .unwrap_or_else(|e| panic!("{label} {}: {e}", input.as_str()));
            assert!(rel(back.p, st.p) < 1e-10, "{label} {}: P", input.as_str());
            assert!(
                (back.h - st.h).abs() < 1e-6,
                "{label} {}: h {} vs {}",
                input.as_str(),
                back.h,
                st.h
            );
            assert!(
                rel(back.rho, rho) < 1e-8,
                "{label} {}: ρ {} vs {rho}",
                input.as_str(),
                back.rho
            );
            assert!(
                rel(back.t, t) < 1e-10,
                "{label} {}: T {} vs {t}",
                input.as_str(),
                back.t
            );
        }
    }
}

/// Compressed liquids from the default seed (ideal-gas density at 300 K):
/// subcooled N₂ at 2.1 bar and 84 K (0.6 K below saturation) and 70 K, at
/// 1.2 bar and 65 K; subcooled N₂O at 2 bar and 190 K and at 1 bar and
/// 183 K (0.7 K above its triple point); each with a helium trace
/// Y_He ∈ {0, 1e-6, 1e-3}.  Below Y_He = 1e-3 the condensable is a
/// compressed liquid at its partial density; at 1e-3 the 84 K and 65 K N₂
/// and both N₂O states are a gas carrying fog.  The reference is the `(P, T)` state
/// (a bracketed density root).  Round trips of the `(P, h)`, `(P, s)` and
/// `(P, u)` flashes: T and ρ to 1e-10 relative, P to the flash's own bar,
/// 1e-13 · max(1, ρ (∂p/∂ρ)_T / P), which bounds the implied ρ error by
/// 1e-13.  At Y_He = 0, the pure HEOS fluid's `(P, h)` flash, 1e-9 relative
/// in T and ρ (two solvers, each converged far below that).  A repeated
/// flash after others returns the same bits: the result does not depend on
/// the pooled states' history.
#[test]
fn flashes_of_compressed_liquids_converge_from_the_default_seed() {
    let cases = [
        ("Nitrogen", 2.1e5, 84.0),
        ("Nitrogen", 2.1e5, 70.0),
        ("Nitrogen", 1.2e5, 65.0),
        ("NitrousOxide", 2.0e5, 190.0),
        ("NitrousOxide", 1.0e5, 183.0),
    ];
    for (name, p, t) in cases {
        let m = mix(&["Helium", name]);
        let pure = RealFluid::new(name).unwrap();
        for y_he in [0.0, 1e-6, 1e-3] {
            let y = [y_he, 1.0 - y_he];
            let label = format!("{name} {p} Pa {t} K, Y_He {y_he}");
            let st = m.state_pt(p, t, &y, false).unwrap();
            if y_he < 1e-3 {
                let liquid = st.components[1].unwrap().phase;
                assert_eq!(liquid, FluidPhase::Liquid, "{label}");
            }
            let flashes = [
                (MixtureFlashInput::Enthalpy, st.h),
                (MixtureFlashInput::Entropy, st.s),
                (MixtureFlashInput::InternalEnergy, st.u),
            ];
            for (input, target) in flashes {
                let back = m
                    .flash(p, input, target, &y, None, false)
                    .unwrap_or_else(|e| panic!("{label} {}: {e}", input.as_str()));
                let what = format!("{label} {}", input.as_str());
                assert!(rel(back.t, t) < 1e-10, "{what}: T {}", back.t);
                assert!(
                    rel(back.rho, st.rho) < 1e-10,
                    "{what}: ρ {} vs {}",
                    back.rho,
                    st.rho
                );
                let bar = 1e-13 * (back.rho * back.dp_drho / p).max(1.0);
                assert!(rel(back.p, p) <= bar, "{what}: P {} (bar {bar:e})", back.p);
                assert!(
                    (back.h - st.h).abs() < 1e-6,
                    "{what}: h {} vs {}",
                    back.h,
                    st.h
                );
            }
            let first = m.state_ph(p, st.h, &y, None, false).unwrap();
            if y_he == 0.0 {
                let r = pure.state_ph(p, st.h).unwrap();
                assert!(
                    rel(first.t, r.t) < 1e-9,
                    "{label}: T {} vs {}",
                    first.t,
                    r.t
                );
                assert!(
                    rel(first.rho, r.rho) < 1e-9,
                    "{label}: ρ {} vs {}",
                    first.rho,
                    r.rho
                );
            }
            let other = m.state_ph(2.0 * p, st.h + 1e4, &y, None, false);
            assert!(other.is_ok(), "{label}: a second flash");
            let again = m.state_ph(p, st.h, &y, None, false).unwrap();
            assert_eq!(again.rho.to_bits(), first.rho.to_bits(), "{label}");
            assert_eq!(again.t.to_bits(), first.t.to_bits(), "{label}");
        }
    }
}

/// A dome crossing inside one flash: ullage He + N₂O at 5.5 MPa cooled from
/// superheated to fogged at fixed P, every state flashed from the default
/// seed.  The condensate fraction rises from 0 once p_N₂O reaches p_sat(T),
/// and the round trip holds on both sides (1e-10 relative in P).
#[test]
fn ph_flash_through_the_condensation_point() {
    let m = mix(&["Helium", "NitrousOxide"]);
    let y = [0.004, 0.996];
    let p = 5.5e6;
    let hot = m.state_pt(p, 310.0, &y, false).unwrap();
    let cold = m.state_rho_t(500.0, 285.0, &y, false).unwrap();
    let mut fogged = false;
    for i in 0..=20 {
        let h = hot.h + (cold.h - hot.h) * f64::from(i) / 20.0;
        let st = m.state_ph(p, h, &y, None, false).unwrap();
        assert!(rel(st.p, p) < 1e-10 && (st.h - h).abs() < 1e-6);
        fogged |= st.condensate_fractions()[1].is_some();
    }
    assert!(fogged, "the sweep must enter the N₂O dome");
}

/// On the N₂O saturation boundary at 293 K: He–N₂O states 3e-5 inside the
/// dome at the dew point (Y_He = 0.05, condensate 3e-5) and the bubble point
/// (Y_He = 0.002, vapor quality 3e-5).  The (ρ, T) partials of the dome
/// (`dome_partials`, Clapeyron and the saturation-line slopes) are the
/// in-dome limits: central differences at steps that stay inside on both
/// sides (1e-7 ρ and 1e-4 K, checked) agree to 1e-7 of the natural scale,
/// as in `rho_t_y_partials_match_finite_differences` (measured ≤ 1.1e-8).
/// Across the boundary the state is only C⁰: the equilibrium sound speed
/// jumps (measured 261 → 291 m/s at the dew point, 64.5 → 403 m/s at the
/// bubble point, the single-phase side at the mirrored partial density).
#[test]
fn dome_edge_partials_are_the_in_dome_limits() {
    let m = mix(&["Helium", "NitrousOxide"]);
    let t = 293.0;
    let in_dome = |s: &MixtureState| s.components[1].unwrap().quality.is_some();
    for (label, dew, y_he, eps) in [
        ("dew point", true, 0.05, 2.4e-5),
        ("bubble point", false, 0.002, -1.2e-4),
    ] {
        let (mut out, mut inside) = if dew { (100.0, 300.0) } else { (900.0, 500.0) };
        for _ in 0..200 {
            let mid = 0.5 * (out + inside);
            if in_dome(&m.state_rho_t(mid, t, &[0.0, 1.0], false).unwrap()) {
                inside = mid;
            } else {
                out = mid;
            }
        }
        let y = [y_he, 1.0 - y_he];
        let rho = inside / (1.0 - y_he) * (1.0 + eps);
        let at = |r: f64, tt: f64| m.state_rho_t(r, tt, &y, false).unwrap();
        let st = at(rho, t);
        let q = st.components[1].unwrap().quality.unwrap();
        let frac = if dew { 1.0 - q } else { q };
        assert!((frac - 3e-5).abs() < 3e-6, "{label}: {frac:e}");
        let (hr, ht) = (1e-7 * rho, 1e-4);
        for s in [
            at(rho + hr, t),
            at(rho - hr, t),
            at(rho, t + ht),
            at(rho, t - ht),
        ] {
            assert!(in_dome(&s), "{label}: a step left the dome");
        }
        let e_scale = st.p / st.rho + st.cv * t;
        let fd_r = |f: &dyn Fn(&MixtureState) -> f64| {
            (f(&at(rho + hr, t)) - f(&at(rho - hr, t))) / (2.0 * hr)
        };
        let fd_t = |f: &dyn Fn(&MixtureState) -> f64| {
            (f(&at(rho, t + ht)) - f(&at(rho, t - ht))) / (2.0 * ht)
        };
        check(label, "dp/dρ", st.dp_drho, fd_r(&|s| s.p), st.p / rho, 1e-7);
        check(
            label,
            "dh/dρ",
            st.dh_drho,
            fd_r(&|s| s.h),
            e_scale / rho,
            1e-7,
        );
        check(label, "dp/dT", st.dp_dt, fd_t(&|s| s.p), st.p / t, 1e-7);
        check(label, "dh/dT", st.dh_dt, fd_t(&|s| s.h), e_scale / t, 1e-7);
        check(label, "cv", st.cv, fd_t(&|s| s.u), e_scale / t, 1e-7);
        let outside = at(inside / (1.0 - y_he) * (1.0 - eps), t);
        assert!(!in_dome(&outside));
        let (a_in, a_out) = (st.sound_speed.unwrap(), outside.sound_speed.unwrap());
        assert!(
            a_out > 1.1 * a_in,
            "{label}: a {a_in} in the dome, {a_out} outside"
        );
    }
}

fn ph_fd(m: &DaltonMixture, st: &MixtureState, y: [f64; 2], label: &str) {
    let d = st.ph.as_ref().unwrap();
    let flash =
        |p: f64, h: f64, yy: [f64; 2]| m.state_ph(p, h, &yy, Some((st.rho, st.t)), false).unwrap();
    let e_scale = st.p / st.rho + st.cv * st.t;
    let (dp, dh) = (1e-5 * st.p, 1e-5 * e_scale);
    let fp = |sgn: f64| flash(st.p + sgn * dp, st.h, y);
    let fh = |sgn: f64| flash(st.p, st.h + sgn * dh, y);
    let (pp, pm, hp, hm) = (fp(1.0), fp(-1.0), fh(1.0), fh(-1.0));
    check(
        label,
        "dρ/dP|h",
        d.drho_dp_h,
        (pp.rho - pm.rho) / (2.0 * dp),
        st.rho / st.p,
        1e-6,
    );
    check(
        label,
        "dT/dP|h",
        d.dt_dp_h,
        (pp.t - pm.t) / (2.0 * dp),
        st.t / st.p,
        1e-6,
    );
    check(
        label,
        "dρ/dh|P",
        d.drho_dh_p,
        (hp.rho - hm.rho) / (2.0 * dh),
        st.rho / e_scale,
        1e-6,
    );
    check(
        label,
        "dT/dh|P",
        d.dt_dh_p,
        (hp.t - hm.t) / (2.0 * dh),
        st.t / e_scale,
        1e-6,
    );
    for k in 0..2 {
        let dy = 1e-5 * y[k];
        let shift = |s: f64| {
            let mut yy = y;
            yy[k] += s * dy;
            flash(st.p, st.h, yy)
        };
        let (a, b) = (shift(1.0), shift(-1.0));
        check(
            label,
            "dρ/dY|P,h",
            d.drho_dy[k],
            (a.rho - b.rho) / (2.0 * dy),
            st.rho / y[k],
            1e-6,
        );
        check(
            label,
            "dT/dY|P,h",
            d.dt_dy[k],
            (a.t - b.t) / (2.0 * dy),
            st.t / y[k],
            1e-6,
        );
    }
}

/// Implicit-function partials of the (P, h, Y) flash against central
/// differences of the flash itself (step 1e-5 relative; the flash converges
/// to 1e-13, so the difference quotient is good to about 1e-8): 1e-6
/// relative of each derivative's natural scale.
#[test]
fn ph_flash_partials_match_finite_differences_of_the_flash() {
    for (label, names, rho, t, y) in states() {
        let m = mix(&names);
        let st0 = m.state_rho_t(rho, t, &y, false).unwrap();
        let st = m.state_ph(st0.p, st0.h, &y, None, false).unwrap();
        ph_fd(&m, &st, y, label);
    }
}

/// The scalar-generic (P, h, Y) flash: values bit-identical to `state_ph`,
/// dual derivatives equal to the implicit-function partials (1e-15
/// relative, same arithmetic up to one rounding).
#[test]
fn scalar_ph_flash_carries_the_ift_partials() {
    let m = mix(&["Helium", "NitrousOxide"]);
    let y = [0.0095, 0.9905];
    let st = m.state_rho_t(155.9, 293.0, &y, false).unwrap();
    let full = m.state_ph(st.p, st.h, &y, None, false).unwrap();
    let d = full.ph.as_ref().unwrap();
    let v = m.state_ph_scalar(st.p, st.h, &[y[0], y[1]], None).unwrap();
    assert_eq!(
        (v.rho.to_bits(), v.t.to_bits()),
        (full.rho.to_bits(), full.t.to_bits())
    );
    let seeded = |dp: f64, dh: f64, dy: [f64; 2]| {
        m.state_ph_scalar(
            Dual::new(st.p, dp),
            Dual::new(st.h, dh),
            &[Dual::new(y[0], dy[0]), Dual::new(y[1], dy[1])],
            None,
        )
        .unwrap()
    };
    let a = seeded(1.0, 0.0, [0.0, 0.0]);
    assert!(rel(a.rho.d, d.drho_dp_h) < 1e-15 && rel(a.t.d, d.dt_dp_h) < 1e-15);
    // u = h − P/ρ: du/dP|h = −1/ρ + P/ρ² dρ/dP.
    let du = -1.0 / full.rho + full.p / (full.rho * full.rho) * d.drho_dp_h;
    assert!(rel(a.u.d, du) < 1e-12);
    let b = seeded(0.0, 0.0, [1.0, -1.0]);
    assert!(rel(b.rho.d, d.drho_dy[0] - d.drho_dy[1]) < 1e-12);
    assert!(rel(b.t.d, d.dt_dy[0] - d.dt_dy[1]) < 1e-12);
}

/// The `FluidModel` adapter at frozen composition: honest capabilities, the
/// flash and its partials, a cache that returns the computed state bit for
/// bit, the provided dual state, and the (P, s) and (P, u) inversions.
#[test]
fn adapter_at_frozen_composition() {
    let m = Arc::new(mix(&["Helium", "NitrousOxide"]));
    let y = [0.0095, 0.9905];
    let f = m.at_composition(&y).unwrap();
    let caps = f.capabilities();
    assert!(caps.enthalpy_state && caps.derivatives_ph);
    // Two-phase states are reported (a condensed phase next to a gas); the
    // mixture has no saturation curve P_sat(T) of its own.
    assert!(caps.two_phase);
    assert!(!caps.saturation && !caps.dual_pt && !caps.bounded);
    assert!(f.metadata().ideal_gas.is_none());
    let st = m.state_rho_t(155.9, 293.0, &y, true).unwrap();
    let a = f.state_ph(st.p, st.h).unwrap();
    let b = f.state_ph(st.p, st.h).unwrap();
    assert_eq!(a, b);
    assert!(rel(a.rho, 155.9) < 1e-10 && rel(a.t, 293.0) < 1e-12);
    assert!(a.cp.is_some());
    // Wilke's rule between the two components' viscosities.
    let mu = m.transport(&st).mu.unwrap();
    assert!(rel(a.mu, mu) < 1e-12, "{} vs {mu}", a.mu);
    let d = f.derivatives_ph(st.p, st.h).unwrap();
    let dual = f
        .state_ph_dual(Dual::new(st.p, 1.0), Dual::new(st.h, 0.0))
        .unwrap();
    assert_eq!(dual.rho.d.to_bits(), d.drho_dp_h.to_bits());
    let u = f.internal_energy_ph(st.p, st.h).unwrap();
    assert!(rel(u, st.u) < 1e-12);
    assert!(rel(f.enthalpy_from_internal_energy(st.p, st.u).unwrap(), st.h) < 1e-12);
    assert!(
        rel(
            f.temperature_from_internal_energy(st.p, st.u).unwrap(),
            293.0
        ) < 1e-12
    );
    let ps = f.state_ps(st.p, st.s).unwrap();
    assert!(rel(ps.h, st.h) < 1e-12 && rel(ps.t, 293.0) < 1e-12);
    let pt = f.state_pt(st.p, 293.0).unwrap();
    assert!(rel(pt.rho, 155.9) < 1e-10);
}

/// Wilke's rule (viscosity) and the Mason–Saxena form (conductivity): exact
/// pure limit, the binary closed form μ = x₁μ₁/(x₁ + x₂Φ₁₂) +
/// x₂μ₂/(x₂ + x₁Φ₂₁) with the components' own HEOS values (1e-14 relative),
/// Wilke's reciprocity Φ₂₁ = Φ₁₂ (μ₂/μ₁)(M₁/M₂), and a mixture value
/// between the component values, for He–N₂ and He–N₂O at 300 K.
#[test]
fn wilke_and_mason_saxena_transport() {
    // Helium with nitrogen, and with nitrous oxide in the gas (1 MPa, below
    // its 300 K vapor pressure of 5.9 MPa) on the NISTIR 8209 models.
    for (gas, p) in [("Nitrogen", 5.0e6), ("NitrousOxide", 1.0e6)] {
        wilke_and_mason_saxena_transport_of(gas, p);
    }
}

fn wilke_and_mason_saxena_transport_of(gas: &str, p: f64) {
    let m = mix(&["Helium", gas]);
    let t = 300.0;
    let pure = m.state_pt(p, t, &[0.0, 1.0], true).unwrap();
    let mut s = HeosState::by_name(gas).unwrap();
    s.update(InputPair::DmassT, pure.rho, t).unwrap();
    let tr = m.transport(&pure);
    assert_eq!(tr.mu.unwrap().to_bits(), s.viscosity().unwrap().to_bits());
    assert_eq!(tr.k.unwrap().to_bits(), s.conductivity().unwrap().to_bits());

    let y = [0.125, 0.875];
    let st = m.state_pt(p, t, &y, true).unwrap();
    let c = [st.components[0].unwrap(), st.components[1].unwrap()];
    let mm = m.molar_masses();
    let x = &st.mole_fractions;
    let phi = |i: usize, j: usize, v: [f64; 2]| {
        let a = 1.0 + (v[i] / v[j]).sqrt() * (mm[j] / mm[i]).sqrt().sqrt();
        a * a / (8.0 * (1.0 + mm[i] / mm[j])).sqrt()
    };
    let mu = [c[0].mu.unwrap(), c[1].mu.unwrap()];
    assert!(
        rel(
            phi(1, 0, mu),
            phi(0, 1, mu) * (mu[1] / mu[0]) * (mm[0] / mm[1])
        ) < 1e-14
    );
    let wilke =
        x[0] * mu[0] / (x[0] + x[1] * phi(0, 1, mu)) + x[1] * mu[1] / (x[1] + x[0] * phi(1, 0, mu));
    let tr = m.transport(&st);
    assert!(rel(tr.mu.unwrap(), wilke) < 1e-14);
    let k = [c[0].k.unwrap(), c[1].k.unwrap()];
    let ms = x[0] * k[0] / (x[0] + x[1] * 1.065 * phi(0, 1, mu))
        + x[1] * k[1] / (x[1] + x[0] * 1.065 * phi(1, 0, mu));
    assert!(rel(tr.k.unwrap(), ms) < 1e-14);
    assert!(tr.mu.unwrap() > mu[0].min(mu[1]) && tr.mu.unwrap() < mu[0].max(mu[1]));
}

#[test]
fn invalid_compositions_are_typed_errors() {
    let m = mix(&["Helium", "Nitrogen"]);
    let is_mix = |r: Result<MixtureState, FluidError>, f: fn(&MixtureError) -> bool| matches!(r, Err(FluidError::Mixture(ref e)) if f(e));
    assert!(is_mix(
        m.state_rho_t(1.0, 300.0, &[1.0], false),
        |e| matches!(
            e,
            MixtureError::CompositionLength {
                expected: 2,
                got: 1
            }
        )
    ));
    assert!(is_mix(
        m.state_rho_t(1.0, 300.0, &[-1e-3, 1.0], false),
        |e| matches!(e, MixtureError::InvalidMassFraction { .. })
    ));
    assert!(is_mix(
        m.state_rho_t(1.0, 300.0, &[0.0, 0.0], false),
        |e| matches!(e, MixtureError::EmptyComposition)
    ));
    assert!(matches!(
        DaltonMixture::new(&["Helium", "He"]),
        Err(FluidError::Mixture(MixtureError::DuplicateComponent(_)))
    ));
    assert!(matches!(
        DaltonMixture::new(&["Unobtainium"]),
        Err(FluidError::Mixture(MixtureError::UnknownComponent(_)))
    ));
}

/// An absent component's mass-fraction partials are its ideal-gas limit:
/// (∂p/∂Y_k) = ρ R_k T and (∂h/∂Y_k) = h_k(0, T).  Reference: forward
/// differences from Y_k = 0 (step 1e-7; the curvature term is of order
/// ρ_k B_k, below 1e-9 here), 1e-7 relative.
#[test]
fn absent_component_partials_are_the_ideal_gas_limit() {
    let m = mix(&["Helium", "Nitrogen"]);
    let (rho, t) = (50.0, 300.0);
    let st = m.state_rho_t(rho, t, &[0.0, 1.0], false).unwrap();
    let r_he = HeosState::by_name("Helium").unwrap().gas_constant() / m.molar_masses()[0];
    assert!(rel(st.dp_dy[0], rho * r_he * t) < 1e-9);
    let dy = 1e-7;
    let on = m.state_rho_t(rho, t, &[dy, 1.0], false).unwrap();
    assert!(rel(st.dp_dy[0], (on.p - st.p) / dy) < 1e-7);
    assert!(rel(st.dh_dy[0], (on.h - st.h) / dy) < 1e-7);
    assert!(rel(st.du_dy[0], (on.u - st.u) / dy) < 1e-7);
}

/// The vapor-pressure queries of the cavitating venturi and the injector.
/// A pure real fluid answers them with its saturation curve, bit for bit;
/// a mixture with its single condensable component (`condensable`), whose
/// P_sat(T) at Y_He = 0 and 1e-2 is nitrogen's own HEOS value, 1e-14
/// relative.  N₂ with O₂ has two condensables and no vapor pressure.
#[test]
fn vapor_pressure_queries_reduce_to_the_pure_fluid() {
    let f = RealFluid::new("Nitrogen").unwrap();
    assert_eq!(f.has_vapor_pressure(), f.capabilities().saturation);
    assert_eq!(
        f.condensable_critical_temperature().to_bits(),
        f.metadata().critical_temperature.to_bits()
    );
    for t in [70.0, 90.0, 120.0] {
        assert_eq!(
            f.vapor_pressure(t).unwrap().to_bits(),
            f.saturation_pressure(t).unwrap().to_bits()
        );
    }
    let m = Arc::new(mix(&["Helium", "Nitrogen"]));
    for y in [[0.0, 1.0], [1e-2, 0.99]] {
        let a = m.at_composition(&y).unwrap();
        assert!(a.has_vapor_pressure());
        assert_eq!(
            a.condensable_critical_temperature(),
            f.metadata().critical_temperature
        );
        let pv = a.vapor_pressure(90.0).unwrap();
        assert!(
            rel(pv, f.saturation_pressure(90.0).unwrap()) < 1e-14,
            "{y:?}"
        );
    }
    let air = Arc::new(mix(&["Nitrogen", "Oxygen"]));
    let a = air.at_composition(&[0.77, 0.23]).unwrap();
    assert!(!a.has_vapor_pressure());
    assert!(a.vapor_pressure(90.0).is_err());
}

/// The bubble and dew edges of He–N₂ at 2 bar.  Reference: nitrogen's
/// saturation state at Y_He = 0, 1e-9 relative in T and 1e-12 in h
/// against the latent heat; continuous at Y_He → 0 (the step from 0 to
/// 1e-9 at most twice the step from 1e-9 to 2e-9 plus 1e-12 K); the bubble
/// edge below the dew edge with helium present; and at Y_He = 1e-2, where
/// the helium's partial pressure over the liquid exceeds 2 bar down to the
/// triple point, the bubble edge at the triple point.  No edges with two
/// condensables or above the critical pressure.
#[test]
fn saturation_edges_reduce_to_the_pure_dome() {
    let f = RealFluid::new("Nitrogen").unwrap();
    let p = 2e5;
    let s = f.saturation(p).unwrap();
    let m = mix(&["Helium", "Nitrogen"]);
    let e = |yh: f64| m.saturation_edges(p, &[yh, 1.0 - yh]).unwrap().unwrap();
    let e0 = e(0.0);
    let lat = s.hg - s.hf;
    assert!(rel(e0.bubble.t, s.tsat) < 1e-9 && rel(e0.dew.t, s.tsat) < 1e-9);
    assert!((e0.bubble.h - s.hf).abs() < 1e-12 * lat);
    assert!((e0.dew.h - s.hg).abs() < 1e-12 * lat);
    let (e1, e2) = (e(1e-9), e(2e-9));
    for (a, b, c) in [
        (e0.bubble.t, e1.bubble.t, e2.bubble.t),
        (e0.dew.t, e1.dew.t, e2.dew.t),
    ] {
        assert!((b - a).abs() <= 2.0 * (c - b).abs() + 1e-12, "{a} {b} {c}");
    }
    let e3 = e(1e-3);
    assert!(e3.bubble.t < e3.dew.t && e3.dew.t < s.tsat);
    let e4 = e(1e-2);
    let t_triple = f.limits().unwrap().tmin;
    assert!((e4.bubble.t - t_triple).abs() < 1e-9, "{}", e4.bubble.t);
    assert!(e4.bubble.h < e4.dew.h);
    let air = mix(&["Nitrogen", "Oxygen"]);
    assert!(air.saturation_edges(p, &[0.77, 0.23]).unwrap().is_none());
    assert!(m.saturation_edges(4e6, &[0.0, 1.0]).unwrap().is_none());
}

/// A liquid with a trace of gas is two-phase: its quality is the gas mass
/// fraction (Y_He here), and without helium it is the pure liquid.  The
/// sensible c_p stays finite and continuous (1e-6 relative at Y_He = 1e-9;
/// no component is inside its dome).  Nitrogen at 1 MPa and 80 K.
#[test]
fn a_liquid_with_a_trace_gas_is_two_phase_at_the_gas_fraction() {
    let f = RealFluid::new("Nitrogen").unwrap();
    let h = f.enthalpy(1e6, 80.0).unwrap();
    let m = Arc::new(mix(&["Helium", "Nitrogen"]));
    let pure = f.state_ph(1e6, h).unwrap();
    let a0 = m
        .at_composition(&[0.0, 1.0])
        .unwrap()
        .state_ph(1e6, h)
        .unwrap();
    assert_eq!(a0.phase, FluidPhase::Liquid);
    assert_eq!(a0.quality, None);
    let a1 = m
        .at_composition(&[1e-9, 1.0 - 1e-9])
        .unwrap()
        .state_ph(1e6, h)
        .unwrap();
    assert_eq!(a1.phase, FluidPhase::TwoPhase);
    assert!(rel(a1.quality.unwrap(), 1e-9) < 1e-12);
    assert!(rel(a1.cp.unwrap(), pure.cp.unwrap()) < 1e-6);
}

/// A mixture is supercritical only when every present component is above
/// its critical point; a gas that holds a component below it is vapor, or
/// two-phase once that component is inside its dome.  Critical points
/// (HEOS): He 5.195 K, 0.2276 MPa; N₂ 126.19 K, 3.396 MPa; N₂O 309.52 K,
/// 7.245 MPa.  The labels are exact: no tolerance.
#[test]
fn a_mixture_is_supercritical_only_when_every_component_is() {
    let label = |names: &[&str], p: f64, t: f64, y: [f64; 2]| {
        let st = mix(names).state_pt(p, t, &y, false).unwrap();
        (st.phase(), st)
    };
    let he_n2o = ["Helium", "NitrousOxide"];
    // N₂O at 288 K is below T_c; its saturation pressure there is 4.9 MPa.
    // Half the moles helium: N₂O vapor at about 3 MPa partial pressure.
    let (phase, st) = label(&he_n2o, 6e6, 288.0, [0.0833, 0.9167]);
    assert_eq!(phase, FluidPhase::Vapor);
    let [he, n2o] = [st.components[0].unwrap(), st.components[1].unwrap()];
    assert!(he.above_critical && !n2o.above_critical);
    assert_eq!(n2o.phase, FluidPhase::Vapor);
    // Less helium: N₂O condenses at its partial density (fog).
    let (phase, st) = label(&he_n2o, 6e6, 288.0, [0.004, 0.996]);
    assert_eq!(phase, FluidPhase::TwoPhase);
    assert!(st.has_two_phase_component());
    // Above both critical points.
    let (phase, _) = label(&he_n2o, 9e6, 350.0, [0.05, 0.95]);
    assert_eq!(phase, FluidPhase::Supercritical);
    let he_n2 = ["Helium", "Nitrogen"];
    assert_eq!(
        label(&he_n2, 5e6, 200.0, [0.1, 0.9]).0,
        FluidPhase::Supercritical
    );
    // N₂ above T_c below P_c is a vapor, as the pure fluid labels it.
    assert_eq!(label(&he_n2, 1e6, 200.0, [0.1, 0.9]).0, FluidPhase::Vapor);
}

/// The label of a trace of helium is the pure fluid's on both sides of
/// N₂'s critical pressure: above T_c (200 K) and below it (90 K, where the
/// pure fluid labels a state at or above P_c supercritical), and below P_c.
#[test]
fn the_mixture_label_is_the_pure_label_at_a_trace_of_helium() {
    let f = RealFluid::new("Nitrogen").unwrap();
    let m = mix(&["Helium", "Nitrogen"]);
    for (p, t, expected) in [
        (5e6, 200.0, FluidPhase::Supercritical),
        (5e6, 90.0, FluidPhase::Supercritical),
        (1e6, 200.0, FluidPhase::Vapor),
    ] {
        let pure = f.state_ph(p, f.enthalpy(p, t).unwrap()).unwrap().phase;
        assert_eq!(pure, expected, "pure N2 at {p} Pa, {t} K");
        for y in [0.0, 1e-9] {
            let st = m.state_pt(p, t, &[y, 1.0 - y], false).unwrap();
            assert_eq!(st.phase(), pure, "Y_He = {y} at {p} Pa, {t} K");
        }
    }
}
