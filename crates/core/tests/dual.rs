//! Port of src/core/__tests__/dual.test.ts, plus generic-`Scalar` checks that
//! the single-source residual style agrees between `f64` and `Dual`.

use openflume_core::dual::{
    abs, add, constant, derivative, div, exp, log, max, min, mul, neg, pow, sqr, sqrt, sub, tanh,
    value, variable,
};
use openflume_core::math::DetMath;
use openflume_core::scalar::Scalar;

/// Small tolerance for floating-point comparisons.
const EPS: f64 = 1e-12;

fn expect_close(a: f64, b: f64) {
    assert!((a - b).abs() < EPS, "{a} vs {b}");
}

mod dual_arithmetic {
    use super::*;

    #[test]
    fn constant_has_zero_derivative() {
        let c = constant(5.0);
        assert_eq!(c.v, 5.0);
        assert_eq!(c.d, 0.0);
    }

    #[test]
    fn variable_has_unit_derivative() {
        let x = variable(3.0);
        assert_eq!(x.v, 3.0);
        assert_eq!(x.d, 1.0);
    }

    #[test]
    fn addition() {
        let z = add(variable(2.0), constant(3.0));
        assert_eq!(z.v, 5.0);
        assert_eq!(z.d, 1.0);
    }

    #[test]
    fn subtraction() {
        let z = sub(variable(5.0), constant(3.0));
        assert_eq!(z.v, 2.0);
        assert_eq!(z.d, 1.0);
    }

    #[test]
    fn negation() {
        let z = neg(variable(4.0));
        assert_eq!(z.v, -4.0);
        assert_eq!(z.d, -1.0);
    }

    #[test]
    fn multiplication() {
        let z = mul(variable(3.0), constant(4.0));
        assert_eq!(z.v, 12.0);
        assert_eq!(z.d, 4.0);
    }

    #[test]
    fn division() {
        let z = div(variable(6.0), constant(2.0));
        assert_eq!(z.v, 3.0);
        assert_eq!(z.d, 0.5);
    }

    #[test]
    fn power_x_squared() {
        let z = pow(variable(3.0), constant(2.0));
        assert_eq!(z.v, 9.0);
        assert_eq!(z.d, 6.0);
    }

    #[test]
    fn power_x_cubed() {
        let z = pow(variable(2.0), constant(3.0));
        assert_eq!(z.v, 8.0);
        assert_eq!(z.d, 12.0);
    }

    #[test]
    fn sqrt_value_and_derivative() {
        let z = sqrt(variable(4.0));
        assert_eq!(z.v, 2.0);
        assert_eq!(z.d, 0.25);
    }

    #[test]
    fn exp_value_and_derivative() {
        let z = exp(variable(0.0));
        assert_eq!(z.v, 1.0);
        assert_eq!(z.d, 1.0);
    }

    #[test]
    fn log_value_and_derivative() {
        let z = log(variable(std::f64::consts::E));
        assert_eq!(z.v, 1.0);
        expect_close(z.d, 1.0 / std::f64::consts::E);
    }

    #[test]
    fn sqr_value_and_derivative() {
        let z = sqr(variable(5.0));
        assert_eq!(z.v, 25.0);
        assert_eq!(z.d, 10.0);
    }

    #[test]
    fn tanh_value_and_derivative() {
        let z = tanh(variable(0.0));
        assert_eq!(z.v, 0.0);
        assert_eq!(z.d, 1.0);
    }
}

mod composed_expressions {
    use super::*;

    #[test]
    fn polynomial_3x2_plus_2x_plus_1() {
        let x = variable(2.0);
        let z = add(
            add(mul(constant(3.0), sqr(x)), mul(constant(2.0), x)),
            constant(1.0),
        );
        assert_eq!(z.v, 17.0);
        assert_eq!(z.d, 14.0); // 6x + 2 = 14
    }

    #[test]
    fn sqrt_of_x2_plus_1() {
        let x = variable(3.0);
        let z = sqrt(add(sqr(x), constant(1.0)));
        assert_eq!(z.v, 10.0_f64.sqrt());
        expect_close(z.d, 3.0 / 10.0_f64.sqrt());
    }

    #[test]
    fn exp_of_minus_x2() {
        let x = variable(1.0);
        let z = exp(neg(sqr(x)));
        assert_eq!(z.v, (-1.0_f64).dexp());
        expect_close(z.d, -2.0 * (-1.0_f64).dexp());
    }

    #[test]
    fn division_chain_x_over_x_plus_1() {
        let x = variable(2.0);
        let z = div(x, add(x, constant(1.0)));
        assert_eq!(z.v, 2.0 / 3.0);
        expect_close(z.d, 1.0 / 9.0); // 1/(x+1) - x/(x+1)^2 = 1/9
    }

    #[test]
    fn mixed_scalar_and_dual_operands() {
        let x = variable(4.0);
        let z = add(2.0, mul(3.0, x)); // 2 + 3x
        assert_eq!(z.v, 14.0);
        assert_eq!(z.d, 3.0);
    }

    #[test]
    fn operators_are_bit_identical_to_the_functions() {
        let x = variable(4.0);
        assert_eq!(2.0 + 3.0 * x, add(2.0, mul(3.0, x)));
        assert_eq!(1.0 / x - x / 2.0, sub(div(1.0, x), div(x, 2.0)));
        assert_eq!(-x * 2.0, mul(neg(x), 2.0));
    }
}

mod branch_conventions {
    use super::*;

    mod abs_ {
        use super::*;

        #[test]
        fn positive_x_derivative_plus_one() {
            let z = abs(variable(3.0));
            assert_eq!(z.v, 3.0);
            assert_eq!(z.d, 1.0);
        }

        #[test]
        fn negative_x_derivative_minus_one() {
            let z = abs(variable(-3.0));
            assert_eq!(z.v, 3.0);
            assert_eq!(z.d, -1.0);
        }

        #[test]
        fn at_zero_derivative_zero_subgradient_convention() {
            let z = abs(variable(0.0));
            assert_eq!(z.v, 0.0);
            assert_eq!(z.d, 0.0);
        }

        #[test]
        fn near_zero_positive_right_derivative() {
            assert_eq!(abs(variable(1e-8)).d, 1.0);
        }

        #[test]
        fn near_zero_negative_left_derivative() {
            assert_eq!(abs(variable(-1e-8)).d, -1.0);
        }
    }

    mod min_ {
        use super::*;

        #[test]
        fn a_less_than_b_picks_a_derivative() {
            let z = min(variable(1.0), constant(3.0));
            assert_eq!(z.v, 1.0);
            assert_eq!(z.d, 1.0);
        }

        #[test]
        fn a_greater_than_b_picks_b_derivative() {
            let z = min(variable(5.0), constant(3.0));
            assert_eq!(z.v, 3.0);
            assert_eq!(z.d, 0.0);
        }

        #[test]
        fn at_tie_average_subgradient() {
            let z = min(variable(2.0), variable(2.0));
            assert_eq!(z.v, 2.0);
            assert_eq!(z.d, 1.0); // (1 + 1) / 2 = 1
        }

        #[test]
        fn at_tie_with_different_slopes_average() {
            let a = add(mul(constant(2.0), variable(1.0)), constant(0.0)); // 2x, d=2 at x=1
            let b = add(mul(constant(3.0), variable(1.0)), constant(-1.0)); // 3x-1, d=3 at x=1
            // At x=1: a=2, b=2 (tie)
            let z = min(a, b);
            assert_eq!(z.v, 2.0);
            assert_eq!(z.d, 2.5); // (2 + 3) / 2
        }
    }

    mod max_ {
        use super::*;

        #[test]
        fn a_greater_than_b_picks_a_derivative() {
            let z = max(variable(5.0), constant(3.0));
            assert_eq!(z.v, 5.0);
            assert_eq!(z.d, 1.0);
        }

        #[test]
        fn a_less_than_b_picks_b_derivative() {
            let z = max(variable(1.0), constant(3.0));
            assert_eq!(z.v, 3.0);
            assert_eq!(z.d, 0.0);
        }

        #[test]
        fn at_tie_average_subgradient() {
            let a = add(mul(constant(2.0), variable(1.0)), constant(0.0));
            let b = add(mul(constant(3.0), variable(1.0)), constant(-1.0));
            let z = max(a, b);
            assert_eq!(z.v, 2.0);
            assert_eq!(z.d, 2.5);
        }
    }
}

mod value_derivative_helpers {
    use super::*;

    #[test]
    fn extract_from_number() {
        assert_eq!(value(5.0), 5.0);
        assert_eq!(derivative(5.0), 0.0);
    }

    #[test]
    fn extract_from_dual() {
        let d = variable(7.0);
        assert_eq!(value(d), 7.0);
        assert_eq!(derivative(d), 1.0);
    }
}

/// Domain-edge conventions inherited from dual.ts (not covered by the TS
/// suite, pinned here because generic residual code relies on them).
mod domain_edges {
    use super::*;

    #[test]
    fn division_by_zero_value_is_signed_infinity_with_zero_derivative() {
        let z = div(variable(3.0), constant(0.0));
        assert_eq!((z.v, z.d), (f64::INFINITY, 0.0));
        let z = div(variable(-3.0), constant(0.0));
        assert_eq!((z.v, z.d), (f64::NEG_INFINITY, 0.0));
        let z = div(variable(0.0), constant(0.0)); // 0/0 is +inf, never NaN
        assert_eq!((z.v, z.d), (f64::INFINITY, 0.0));
    }

    #[test]
    fn pow_falls_back_to_zero_derivative_outside_its_domain() {
        let z = pow(variable(0.0), constant(2.0));
        assert_eq!((z.v, z.d), (0.0, 0.0));
        let z = pow(variable(-2.0), constant(2.0));
        assert_eq!((z.v, z.d), (4.0, 0.0));
        let z = pow(variable(-2.0), constant(0.5)); // NaN value -> 0
        assert_eq!((z.v, z.d), (0.0, 0.0));
        let z = pow(variable(0.0), constant(-1.0)); // +inf value -> 0
        assert_eq!((z.v, z.d), (0.0, 0.0));
    }

    #[test]
    fn pow_differentiates_the_exponent_too() {
        // d/db 2^b = 2^b ln 2
        let z = pow(constant(2.0), variable(3.0));
        assert_eq!(z.v, 8.0);
        expect_close(z.d, 8.0 * 2.0_f64.dln());
    }

    #[test]
    fn sqrt_and_logs_clamp_non_positive_arguments() {
        let z = sqrt(variable(0.0));
        assert_eq!((z.v, z.d), (0.0, 0.0));
        let z = sqrt(variable(-4.0));
        assert_eq!((z.v, z.d), (0.0, 0.0));
        let z = log(variable(0.0));
        assert_eq!((z.v, z.d), (f64::NEG_INFINITY, 0.0));
        let z = log(variable(-1.0));
        assert_eq!((z.v, z.d), (f64::NEG_INFINITY, 0.0));
    }
}

/// The Scalar trait: one residual, two instantiations.
mod generic_scalar {
    use super::*;

    /// A residual shaped like the solver's momentum rows: smooth + branchy.
    fn residual<S: Scalar>(mdot: S, rho: f64, area: f64) -> S {
        let k = S::constant(2.5);
        let dp = k * mdot * mdot.abs() / (2.0 * rho * area * area);
        let blend = (mdot.abs() * 100.0).tanh();
        let floor = (mdot.abs() + 1e-3).powc(0.9).js_max(S::constant(1e-6));
        dp * blend + floor.sqr().ln() - S::constant(1.0).rsub(3.0) + mdot.rdiv(4.0)
    }

    #[test]
    fn f64_and_dual_values_agree() {
        for m in [-3.0, -0.2, 0.05, 0.7, 5.0] {
            let plain = residual(m, 1000.0, 0.01);
            let dual = residual(variable(m), 1000.0, 0.01);
            assert_eq!(plain, dual.v, "m = {m}");
        }
    }

    #[test]
    fn dual_derivative_matches_central_difference() {
        for m in [-3.0, -0.2, 0.05, 0.7, 5.0] {
            let h = 1e-6 * m.abs().max(1e-3);
            let fd = (residual(m + h, 1000.0, 0.01) - residual(m - h, 1000.0, 0.01)) / (2.0 * h);
            let ad = residual(variable(m), 1000.0, 0.01).d;
            let scale = ad.abs().max(1.0);
            assert!((fd - ad).abs() / scale < 1e-5, "m = {m}: fd {fd} ad {ad}");
        }
    }

    #[test]
    fn trait_constants_and_accessors() {
        const { assert!(!<f64 as Scalar>::HAS_DERIVATIVE) };
        const { assert!(<openflume_core::dual::Dual as Scalar>::HAS_DERIVATIVE) };
        assert_eq!(<f64 as Scalar>::from_f64(2.0), 2.0);
        assert_eq!(Scalar::derivative(3.0_f64), 0.0);
        let d = variable(3.0);
        assert_eq!((Scalar::value(d), Scalar::derivative(d)), (3.0, 1.0));
    }

    #[test]
    fn js_max_min_follow_js_for_f64_and_dual_ties_for_dual() {
        // The f64 pitfall: NaN must propagate, unlike f64::max.
        assert!(Scalar::js_max(f64::NAN, 1.0).is_nan());
        assert!(Scalar::js_min(1.0, f64::NAN).is_nan());
        assert!(Scalar::js_clamp(f64::NAN, 0.0, 1.0).is_nan());
        assert_eq!(Scalar::js_clamp(5.0_f64, 0.0, 3.0), 3.0);
        // Dual: average subgradient at a tie.
        let z = Scalar::js_max(variable(2.0) * 2.0, variable(2.0) * 3.0 - 2.0);
        assert_eq!((z.v, z.d), (4.0, 2.5));
        let z = Scalar::js_clamp(variable(5.0), constant(0.0), constant(3.0));
        assert_eq!((z.v, z.d), (3.0, 0.0));
    }

    #[test]
    fn extra_functions_chain_rule() {
        let x = variable(0.7);
        expect_close(Scalar::sin(x).d, 0.7_f64.dcos());
        expect_close(Scalar::cos(x).d, -0.7_f64.dsin());
        expect_close(Scalar::tan(x).d, 1.0 / 0.7_f64.dcos().dpowi(2));
        expect_close(Scalar::atan(x).d, 1.0 / (1.0 + 0.49));
        expect_close(Scalar::hypot(x, constant(2.4)).d, 0.7 / 0.7_f64.dhypot(2.4));
        expect_close(Scalar::atan2(x, constant(2.4)).d, 2.4 / (0.49 + 2.4 * 2.4));
        assert_eq!(Scalar::sign(variable(-3.0)).d, 0.0);
        assert_eq!(Scalar::floor(variable(2.5)).v, 2.0);
        assert_eq!(Scalar::ceil(variable(2.5)).v, 3.0);
        let r = Scalar::recip(variable(4.0));
        assert_eq!((r.v, r.d), (0.25, -1.0 / 16.0));
        let p = Scalar::powi(variable(3.0), 3);
        assert_eq!((p.v, p.d), (27.0, 27.0));
    }
}
