//! Port of `areaChangeReversal.test.ts`.
//!
//! 1. Flow reversal: the reversible (Bernoulli) term must change sign with ṁ;
//!    declaring the geometry either way must give an antisymmetric ΔP.
//! 2. `settings.momentumFlux`: AreaChange already carries its reversible term,
//!    so it exposes no taper `area_out` (the momentum-flux acceleration must
//!    not add a second one) and gives the kinetic-energy terms its true end
//!    areas through `end_areas`.

use openflume_core::components::{
    AreaChange, BranchComponent as _, BranchEnd, DropContext, kinetic_end_area,
};
use openflume_core::dual::{Dual, variable};

const A_SMALL: f64 = 1e-3;
const A_LARGE: f64 = 2.5e-3;
const MDOT: f64 = 2.0;
const GEOMETRIES: [(&str, f64, f64); 2] = [
    ("expansion", A_SMALL, A_LARGE),
    ("contraction", A_LARGE, A_SMALL),
];

#[test]
fn component_dp_is_antisymmetric_under_mdot_a_in_a_out_swap() {
    let rho = 998.0;
    let ctx = DropContext::default();
    for (label, a_in, a_out) in GEOMETRIES {
        let fwd = AreaChange::new(a_in, a_out);
        let rev = AreaChange::new(a_out, a_in);
        for m in [1e-3, 0.3, MDOT, 7.0] {
            let dp_f = fwd.pressure_drop(m, rho, 1e-3, &ctx).unwrap();
            let dp_r = rev.pressure_drop(-m, rho, 1e-3, &ctx).unwrap();
            assert!((dp_f + dp_r).abs() < 1e-9 * dp_f.abs(), "{label} m={m}");
            // Dual path: same value and slope (ΔP is odd in ṁ, so d/dṁ is even).
            let d_f = fwd
                .pressure_drop_dual(variable(m), Dual::from(rho), Dual::from(1e-3), &ctx)
                .unwrap();
            let d_r = rev
                .pressure_drop_dual(variable(-m), Dual::from(rho), Dual::from(1e-3), &ctx)
                .unwrap();
            assert!((d_f.v - dp_f).abs() < 5e-10);
            assert!((d_r.v - dp_r).abs() < 5e-10);
            assert!((d_f.d - d_r.d).abs() < 1e-9 * d_f.d.abs(), "{label} m={m}");
        }
    }
}

#[test]
fn expansion_recovers_pressure_and_contraction_loses_it_in_either_declaration() {
    let rho = 998.0;
    let ctx = DropContext::default();
    // expansion declared small→large: fwd flow recovers pressure (ΔP < 0)
    let exp = AreaChange::new(A_SMALL, A_LARGE);
    assert!(exp.pressure_drop(MDOT, rho, 1e-3, &ctx).unwrap() < 0.0);
    // the same physical geometry declared reversed, carrying ṁ < 0
    let exp_rev = AreaChange::new(A_LARGE, A_SMALL);
    assert!(exp_rev.pressure_drop(-MDOT, rho, 1e-3, &ctx).unwrap() > 0.0);
    // contraction loses pressure
    let con = AreaChange::new(A_LARGE, A_SMALL);
    assert!(con.pressure_drop(MDOT, rho, 1e-3, &ctx).unwrap() > 0.0);
}

#[test]
fn exposes_no_taper_area_out_but_gives_kinetic_energy_terms_the_true_end_areas() {
    let ac = AreaChange::new(A_LARGE, A_SMALL);
    assert_eq!(ac.area_out(), None);
    assert_eq!(ac.area(), Some(A_LARGE));
    assert_eq!(kinetic_end_area(&ac, BranchEnd::From), Some(A_LARGE));
    assert_eq!(kinetic_end_area(&ac, BranchEnd::To), Some(A_SMALL));
}

mod pending {
    #[test]
    #[ignore = "pending: solver port"]
    fn declared_either_way_in_a_network_gives_the_antisymmetric_dp() {
        unimplemented!(
            "areaChangeReversal › 'declared either way in a network' (expansion, contraction)"
        );
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn incompressible_dp_is_unchanged_by_momentum_flux() {
        unimplemented!(
            "areaChangeReversal › AreaChange with settings.momentumFlux (2 geometries × 2 declarations)"
        );
    }
}
