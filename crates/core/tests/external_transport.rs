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
//! needed).  The validation and network-solve cases are `#[ignore]`d stubs.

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

mod external_transport_fluids_validation {
    macro_rules! pending_validate {
        ($($name:ident: $what:literal,)+) => {$(
            #[test]
            #[ignore = "pending: validate port"]
            fn $name() {
                unimplemented!("{}", concat!("TS: ", $what, " — re-enable when `validate` lands"));
            }
        )+};
    }

    pending_validate! {
        still_rejects_r21_by_default_and_the_message_names_the_opt_in:
            "errors include '\"R21\"' + 'no viscosity' and 'transport = \"external\"'",
        accepts_r21_declared_external_in_a_flow_source_network_with_a_custom_h:
            "validate_network(r21Tube()) == []",
        accepts_a_literal_h_convection_conductor_on_an_external_fluid:
            "validate_network(r21Tube({h: 500})) == []",
        allows_a_user_param_that_happens_to_be_called_mu:
            "expression 'params.mu * 0 + 500' raises no 'custom h expression' error",
        rejects_pipe_friction_on_an_external_fluid_with_a_clear_error:
            "'Branch b2' + '\"pipe\"' + 'viscosity'",
        rejects_a_built_in_convection_correlation_on_an_external_fluid:
            "dittusBoelter + 'viscosity'",
        rejects_a_custom_expression_that_reads_the_absent_built_in_transport:
            "4 expressions (G*D/mu, Re, Pr, k/D) ⇒ 'custom h expression reads'",
        rejects_an_unknown_transport_declaration:
            "transport 'builtin' ⇒ 'params.transport must be'",
        does_not_change_the_verdict_on_a_fluid_that_has_transport_and_no_declaration:
            "Water, no declaration ⇒ no 'viscosity' errors",
    }
}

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
