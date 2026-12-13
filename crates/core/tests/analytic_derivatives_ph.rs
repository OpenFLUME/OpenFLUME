//! Port of `analyticDerivativesPH.test.ts`: closed-form `derivatives_ph` of the
//! analytic fluid models vs central finite differences of their own
//! `state_ph`.  These partials feed the coupled-h Newton system's dual-number
//! Jacobian, so an error here shows up as a wrong search direction, not a wrong
//! answer — exactly the kind of bug that converges slowly instead of failing
//! loudly.

use openflume_core::fluids::{ExpandableLiquid, FluidModel, IdealGas, IncompressibleLiquid};

struct Fd {
    drho_dp_h: f64,
    drho_dh_p: f64,
    dt_dp_h: f64,
    dt_dh_p: f64,
}

fn fd_partials(fluid: &dyn FluidModel, p: f64, h: f64) -> Fd {
    let dp = f64::max(p.abs() * 1e-6, 1e-2);
    let dh = f64::max(h.abs() * 1e-6, 1e-2);
    let pp = fluid.state_ph(p + dp, h).unwrap();
    let pm = fluid.state_ph(p - dp, h).unwrap();
    let hp = fluid.state_ph(p, h + dh).unwrap();
    let hm = fluid.state_ph(p, h - dh).unwrap();
    Fd {
        drho_dp_h: (pp.rho - pm.rho) / (2.0 * dp),
        drho_dh_p: (hp.rho - hm.rho) / (2.0 * dh),
        dt_dp_h: (pp.t - pm.t) / (2.0 * dp),
        dt_dh_p: (hp.t - hm.t) / (2.0 * dh),
    }
}

fn cases() -> Vec<(&'static str, Box<dyn FluidModel>, f64, f64)> {
    vec![
        (
            "IncompressibleLiquid (water)",
            Box::new(IncompressibleLiquid::water()),
            3e5,
            4182.0 * 300.0,
        ),
        (
            "IdealGas (air, warm)",
            Box::new(IdealGas::air()),
            1e5,
            1005.0 * 300.0,
        ),
        (
            "IdealGas (air, hot high-P)",
            Box::new(IdealGas::air()),
            2e6,
            1005.0 * 3000.0,
        ),
        (
            "IdealGas (custom combustion gas)",
            Box::new(IdealGas::new(346.0, 1.22, 8.5e-5, 1900.0)),
            6.9e6,
            1900.0 * 3500.0,
        ),
        (
            "ExpandableLiquid (water)",
            Box::new(ExpandableLiquid::water_expandable()),
            5e5,
            4182.0 * 350.0,
        ),
    ]
}

#[test]
fn analytic_derivatives_ph_matches_central_fd_of_state_ph() {
    for (label, fluid, p, h) in cases() {
        let der = fluid.derivatives_ph(p, h).unwrap();
        let fd = fd_partials(fluid.as_ref(), p, h);
        for (key, got, want) in [
            ("drhodP_h", der.drho_dp_h, fd.drho_dp_h),
            ("drhodh_P", der.drho_dh_p, fd.drho_dh_p),
            ("dTdP_h", der.dt_dp_h, fd.dt_dp_h),
            ("dTdh_P", der.dt_dh_p, fd.dt_dh_p),
        ] {
            let scale = f64::max(want.abs(), 1e-12);
            assert!(
                (got - want).abs() / scale < 1e-4,
                "{label} {key}: analytic {got:e} vs FD {want:e}"
            );
        }
    }
}

#[test]
fn analytic_derivatives_ph_agrees_with_the_branch_state_ph_takes_phase_consistency() {
    for (label, fluid, p, h) in cases() {
        assert_eq!(
            fluid.derivatives_ph(p, h).unwrap().phase,
            fluid.state_ph(p, h).unwrap().phase,
            "{label}"
        );
    }
}
