//! Port of `src/core/__tests__/externalTransport.test.ts`.
//!
//! External-transport real fluids (`fluid.params.transport = "external"`).
//!
//! R21 (Freon-21) has density, specific heat and enthalpy in CoolProp but no
//! viscosity or conductivity.  It is rejected by default.  A flowSource-driven
//! thermal network with a custom convection expression that carries its own
//! transport can opt in, and validation then protects the promise.
//!
//! The correlation-level promise — a custom `h` expression that does not read
//! `mu`/`k`/`Re`/`Pr` evaluates on such a fluid, and one that does read the
//! absent transport fails over to the floor instead of inventing a value — is
//! tested here against the recorded R21 properties (no `validate`/solver
//! needed).  The validation cases are in `external_transport_validation.rs`;
//! the network solve is an `#[ignore]`d stub.

mod support;

use openflume_core::correlations::{
    ConvectionCorrelation, FALLBACK_H_FLOOR, evaluate_convection_h,
};
use support::corr::{cond, ctx_ab, recorded, state};

const P0: f64 = 1.5e6;

fn custom_h(expression: &str, with_node_enthalpy: bool) -> f64 {
    let fluid = recorded("r21");
    let h_node = with_node_enthalpy.then(|| fluid.enthalpy_pt(P0, 300.0).unwrap());
    let c = cond(
        ConvectionCorrelation {
            diameter: Some(0.01),
            params: Some([("h0".to_string(), 500.0)].into()),
            ..ConvectionCorrelation::custom(expression)
        },
        0.1 / 4.0,
    );
    evaluate_convection_h(
        &c,
        &ctx_ab(fluid, true),
        &state("A", P0, 300.0, h_node, &[0.02]),
        None,
        None,
    )
    .unwrap()
}

mod external_transport_fluids_correlation_level {
    use super::*;

    #[test]
    fn a_custom_h_that_carries_its_own_transport_evaluates_with_and_without_node_enthalpy() {
        assert_eq!(custom_h("params.h0", false), 500.0);
        assert_eq!(custom_h("params.h0", true), 500.0);
        // mu is 0 for a fluid with no viscosity model: present, finite, harmless
        assert_eq!(custom_h("mu * 0 + 500", true), 500.0);
    }

    #[test]
    fn a_custom_h_that_reads_the_absent_conductivity_fails_over_instead_of_inventing_a_value() {
        // k is not carried: the expression fails to evaluate → fallback floor.
        assert_eq!(custom_h("k / D", true), FALLBACK_H_FLOOR);
        assert_eq!(custom_h("Pr * 0 + 500", true), FALLBACK_H_FLOOR);
    }
}

// The validation block (9 cases) is ported in `external_transport_validation.rs`.

mod external_transport_fluids_solve {
    #[test]
    #[ignore = "pending: solver port + heos adapter"]
    fn solves_an_r21_wall_heated_tube_and_converges_to_the_marched_exponential_approach() {
        // TS: r21Tube nSeg 50 and 100 (custom h = params.h0 = 500 W/m²K,
        // mdot 0.02, wall 340 K ambient, 1.5 MPa): both converge; error vs the
        // RK4-marched dT/dA = h(Tw−T)/(ṁ·cp(T)) halves with segment count
        // (e2 < 0.6·e1); |2·T2 − T1 − T| < 0.05 K; wall heat vs enthalpy rise
        // |Qwall − ΔH|/ΔH < 1e-3.
        unimplemented!("re-enable when `solver` lands");
    }
}
