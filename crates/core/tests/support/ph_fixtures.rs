//! Shared fixtures of `statePHDual.test.ts` / `propertyDerivatives.test.ts`:
//! four fluids with a subcritical and a supercritical pressure each, the
//! single-phase `h` targets fixtured from `(P, T)`, and the finite-difference
//! helpers.  Included with `#[path]` by the two test targets.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use openflume_core::fluids::{FluidModel, RealFluid, RealFluidApi};

pub struct Fixture {
    pub name: &'static str,
    /// Subcritical pressure for liquid/vapor/dome/boundary states.
    pub p: f64,
    /// Supercritical pressure.
    pub psc: f64,
    pub fluid: RealFluid,
    pub tsat: f64,
    pub hf: f64,
    pub hg: f64,
    pub h_liquid: f64,
    pub h_vapor: f64,
    pub h_supercrit: f64,
}

/// `[fluid, subcritical P, supercritical P]`
pub const FLUID_PARAMS: [(&str, f64, f64); 4] = [
    ("Nitrogen", 2e6, 5e6),
    ("NitrousOxide", 3e6, 8e6),
    ("Water", 2e5, 25e6),
    ("Hydrogen", 1e6, 2e6),
];

pub fn fixtures() -> Vec<Fixture> {
    FLUID_PARAMS
        .iter()
        .map(|&(name, p, psc)| {
            let fluid = RealFluid::new(name).unwrap();
            let sat = fluid.saturation_properties(p).unwrap();
            let tc = fluid.critical_temperature();
            // The (P, T) flash only FIXTURES the single-phase h targets; every
            // assertion is against our own state_ph / FDs of it.
            let h_liquid = fluid.enthalpy(p, sat.tsat - 10.0).unwrap();
            let h_vapor = fluid.enthalpy(p, sat.tsat + 40.0).unwrap();
            let h_supercrit = fluid.enthalpy(psc, tc + 50.0).unwrap();
            Fixture {
                name,
                p,
                psc,
                fluid,
                tsat: sat.tsat,
                hf: sat.hf,
                hg: sat.hg,
                h_liquid,
                h_vapor,
                h_supercrit,
            }
        })
        .collect()
}

pub fn rel_err(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

pub fn central_fd(f: impl Fn(f64) -> f64, x: f64, dx: f64) -> f64 {
    (f(x + dx) - f(x - dx)) / (2.0 * dx)
}

/// Second-order one-sided FD: `side = +1` uses x, x+dx, x+2dx; `side = −1`
/// mirrors.
pub fn one_sided_fd(f: impl Fn(f64) -> f64, x: f64, dx: f64, side: f64) -> f64 {
    let f0 = f(x);
    let f1 = f(x + side * dx);
    let f2 = f(x + 2.0 * side * dx);
    side * (-3.0 * f0 + 4.0 * f1 - f2) / (2.0 * dx)
}

fn margins() -> &'static Mutex<BTreeMap<String, f64>> {
    static M: OnceLock<Mutex<BTreeMap<String, f64>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Margin bookkeeping (achieved agreement, printed with `--nocapture`).
pub fn record_margin(key: &str, rel: f64) {
    let mut m = margins().lock().unwrap();
    let e = m.entry(key.to_string()).or_insert(0.0);
    if rel > *e {
        *e = rel;
    }
}

pub fn print_margins(title: &str) {
    let m = margins().lock().unwrap();
    println!("\n[{title}] worst relative errors vs FD of state_ph:");
    for (k, v) in m.iter() {
        println!("  {k:<46} {v:.2e}");
    }
}

pub fn expect_matches_fd(analytic: f64, fd: f64, tol: f64, margin_key: &str, label: &str) {
    let rel = rel_err(analytic, fd);
    record_margin(margin_key, rel);
    assert!(
        rel < tol,
        "{label}: analytic={analytic} FD={fd} (rel {rel:e} ≥ {tol:e})"
    );
}

/// Convenience: the model as the trait object the solver holds.
pub fn as_model(f: &RealFluid) -> &dyn FluidModel {
    f
}
