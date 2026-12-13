//! Port of `orificeReverseFlow.test.ts`.
//!
//! Regression: a compressible orifice (one whose fluid supplies an isentropic
//! exponent, so the solver uses the ṁ − ṁ_expected residual) must carry flow
//! in either direction.  The closure used to pick the upstream/downstream pair
//! by sgn(ṁ); an orifice declared against the pressure gradient then had no
//! root at ṁ < 0 and converged to ṁ ≈ 0.
//!
//! Component level: the momentum-row residual `Orifice::residual_pa` must have
//! its root at `±ṁ_exp` for either declaration, and the dead-end orifice must
//! have its root at zero flow.  The network and transient cases need the
//! solver (and a real-fluid backend for the `realFluid` variants).

use openflume_core::components::Orifice;

const R: f64 = 287.0;
const GAMMA: f64 = 1.4;
const T: f64 = 300.0;

/// Root of the (monotone-decreasing in ṁ) residual by bisection.
fn root(oc: &Orifice, p_from: f64, p_to: f64, rho_hi: f64) -> f64 {
    let (mut lo, mut hi) = (-10.0, 10.0);
    for _ in 0..300 {
        let mid = 0.5 * (lo + hi);
        if oc.residual_pa(mid, p_from, p_to, rho_hi, Some(GAMMA)) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[test]
fn reversed_declaration_gives_the_equal_and_opposite_flow() {
    let oc = Orifice::new(1e-4, 0.6);
    for (p_hi, p_lo) in [(5e5, 3.5e5), (5e5, 1e5), (2e5, 1.999e5)] {
        let rho = p_hi / (R * T);
        let expected = oc.mass_flow_from_state(p_hi, p_lo, rho, Some(GAMMA));
        let fwd = root(&oc, p_hi, p_lo, rho);
        let rev = root(&oc, p_lo, p_hi, rho);
        assert!(
            (fwd - expected).abs() <= 1e-6 * expected,
            "fwd {fwd} vs {expected}"
        );
        assert!(
            (rev + expected).abs() <= 1e-6 * expected,
            "rev {rev} vs {expected}"
        );
    }
}

#[test]
fn dead_end_gas_orifice_has_zero_flow_at_equal_pressures_either_declaration() {
    let oc = Orifice::new(1e-4, 0.6);
    let rho = 4e5 / (R * T);
    assert_eq!(oc.residual_pa(0.0, 4e5, 4e5, rho, Some(GAMMA)), 0.0);
    assert!(root(&oc, 4e5, 4e5, rho).abs() < 1e-9);
}

mod pending {
    macro_rules! pending {
        ($($name:ident: $why:literal => $what:literal,)*) => {$(
            #[test]
            #[ignore = $why]
            fn $name() {
                unimplemented!($what);
            }
        )*};
    }
    pending! {
        network_reversed_declaration_gives_equal_and_opposite_steady_flow: "pending: heos adapter + solver port" =>
            "orificeReverseFlow › 'reversed declaration gives the equal-and-opposite steady flow' (idealGas + realFluid variants)",
        network_dead_end_gas_orifice_has_zero_flow_at_equal_pressures: "pending: solver port" =>
            "orificeReverseFlow › dead-end gas orifice",
        network_steady_dead_end_orifice_reaches_equilibrium_from_any_start: "pending: solver port" =>
            "orificeReverseFlow › steady dead-end orifice reaches P_tank = P_out",
        transient_flow_reversal_through_a_gas_orifice_between_two_tanks: "pending: transient port" =>
            "orificeReverseFlow › transient flow reversal",
        transient_sign_change_with_a_scheduled_boundary: "pending: transient port" =>
            "orificeReverseFlow › transient sign change",
    }
}
