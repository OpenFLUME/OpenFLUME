//! Forward-mode automatic differentiation with dual numbers.
//!
//! A [`Dual`] is a scalar value paired with its derivative with respect to a
//! single seeded input: `{ v: value, d: derivative }`.
//!
//! Conventions for non-differentiable points:
//!   - `abs(0)`: derivative = 0   (subgradient 0)
//!   - `min(a,b)` at a==b: derivative = (da + db)/2   (average subgradient)
//!   - `max(a,b)` at a==b: derivative = (da + db)/2   (average subgradient)
//!
//! These are standard convex-analysis subgradients that avoid favouring either
//! side and keep the derivative finite at the kink.
//!
//! The free functions match the reference `dual.ts` one-for-one (`add`, `div`,
//! `pow`, …) and accept `f64` or [`Dual`] operands (`impl Into<Dual>`, a plain
//! `f64` being a constant). The functions and operators here are the source of
//! the [`Scalar`](crate::scalar::Scalar) implementation for `Dual`; residual
//! code should normally be written generically over `Scalar` instead of calling
//! these directly.
//!
//! Domain-edge conventions (those of `dual.ts`, so the goldens hold; they
//! differ from IEEE `f64` arithmetic, see the table in [`crate::scalar`]):
//!   - `div` by a zero value gives `±∞` (sign of the numerator, `+∞` for a
//!     zero numerator) with derivative 0, never NaN;
//!   - `pow` with a non-positive base or a non-finite result returns a finite
//!     value with derivative 0;
//!   - `sqrt` of a non-positive value is `{0, 0}`;
//!   - `log`/`log10` of a non-positive value is `{-∞, 0}`.

use crate::js_compat::js_pow;
use crate::math::DetMath;
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// Value plus derivative with respect to one seeded input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dual {
    /// The primal value.
    pub v: f64,
    /// The derivative with respect to the seeded input.
    pub d: f64,
}

impl From<f64> for Dual {
    #[inline]
    fn from(x: f64) -> Self {
        constant(x)
    }
}

impl Dual {
    #[inline]
    pub const fn new(v: f64, d: f64) -> Self {
        Dual { v, d }
    }
}

#[inline]
pub fn constant(x: f64) -> Dual {
    Dual { v: x, d: 0.0 }
}

#[inline]
pub fn variable(x: f64) -> Dual {
    Dual { v: x, d: 1.0 }
}

/// `toDual`: promote a plain number to a constant dual (identity on `Dual`).
#[inline]
pub fn to_dual(x: impl Into<Dual>) -> Dual {
    x.into()
}

#[inline]
pub fn add(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    Dual {
        v: a.v + b.v,
        d: a.d + b.d,
    }
}

#[inline]
pub fn sub(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    Dual {
        v: a.v - b.v,
        d: a.d - b.d,
    }
}

#[inline]
pub fn neg(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    Dual { v: -a.v, d: -a.d }
}

#[inline]
pub fn mul(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    Dual {
        v: a.v * b.v,
        d: a.d * b.v + a.v * b.d,
    }
}

#[inline]
pub fn div(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    if b.v == 0.0 {
        // Avoid divide-by-zero; return an indicative fallback so the caller can
        // decide how to handle it (Newton will backtrack if the step is poor).
        return Dual {
            v: if a.v >= 0.0 {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            },
            d: 0.0,
        };
    }
    Dual {
        v: a.v / b.v,
        d: (a.d * b.v - a.v * b.d) / (b.v * b.v),
    }
}

pub fn pow(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    let v = js_pow(a.v, b.v);
    if !v.is_finite() || a.v <= 0.0 {
        // Fallback for domain edge; derivative 0 lets the solver continue
        return Dual {
            v: if v.is_finite() { v } else { 0.0 },
            d: 0.0,
        };
    }
    // d/da(a^b) = b*a^(b-1), d/db(a^b) = a^b * ln(a)
    let d = b.d * v * a.v.dln() + a.d * b.v * js_pow(a.v, b.v - 1.0);
    Dual { v, d }
}

pub fn sqrt(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    if a.v <= 0.0 {
        return Dual { v: 0.0, d: 0.0 };
    }
    let v = a.v.sqrt();
    Dual {
        v,
        d: a.d / (2.0 * v),
    }
}

pub fn abs(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    if a.v > 0.0 {
        return Dual { v: a.v, d: a.d };
    }
    if a.v < 0.0 {
        return Dual { v: -a.v, d: -a.d };
    }
    // Convention at 0: subgradient 0
    Dual { v: 0.0, d: 0.0 }
}

pub fn exp(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    let v = a.v.dexp();
    Dual { v, d: a.d * v }
}

/// Natural logarithm.
pub fn log(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    if a.v <= 0.0 {
        return Dual {
            v: f64::NEG_INFINITY,
            d: 0.0,
        };
    }
    Dual {
        v: a.v.dln(),
        d: a.d / a.v,
    }
}

pub fn log10(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    if a.v <= 0.0 {
        return Dual {
            v: f64::NEG_INFINITY,
            d: 0.0,
        };
    }
    // Deliberately ln(x)/ln(10) as in dual.ts (not f64::log10): the reference
    // dual path differs from Math.log10 in the last ulp and the golden values
    // carry it. `Math.log(10)` is `LN_10` exactly (asserted below); the
    // constant saves a logarithm per call on the friction-factor hot path.
    let ln10 = std::f64::consts::LN_10;
    Dual {
        v: a.v.dln() / ln10,
        d: a.d / (a.v * ln10),
    }
}

pub fn min(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    if a.v < b.v {
        return Dual { v: a.v, d: a.d };
    }
    if a.v > b.v {
        return Dual { v: b.v, d: b.d };
    }
    // Tie: average subgradient
    Dual {
        v: a.v,
        d: (a.d + b.d) / 2.0,
    }
}

pub fn max(a: impl Into<Dual>, b: impl Into<Dual>) -> Dual {
    let (a, b) = (a.into(), b.into());
    if a.v > b.v {
        return Dual { v: a.v, d: a.d };
    }
    if a.v < b.v {
        return Dual { v: b.v, d: b.d };
    }
    // Tie: average subgradient
    Dual {
        v: a.v,
        d: (a.d + b.d) / 2.0,
    }
}

/// Hyperbolic tangent — smooth, fully differentiable.
pub fn tanh(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    let v = a.v.dtanh();
    Dual {
        v,
        d: a.d * (1.0 - v * v),
    }
}

/// Square: x^2, cheaper than pow(x,2).
pub fn sqr(a: impl Into<Dual>) -> Dual {
    let a = a.into();
    Dual {
        v: a.v * a.v,
        d: 2.0 * a.v * a.d,
    }
}

/// Extract the primal value.
#[inline]
pub fn value(a: impl Into<Dual>) -> f64 {
    a.into().v
}

/// Extract the derivative (0 for a plain number).
#[inline]
pub fn derivative(a: impl Into<Dual>) -> f64 {
    a.into().d
}

// ---------------------------------------------------------------------------
// Operators. Mixed `f64`/`Dual` operands promote the number to a constant and
// go through the same formulas as the free functions, so operator code and
// `add(..)`-style code are bit-identical.
// ---------------------------------------------------------------------------

macro_rules! dual_binop {
    ($tr:ident, $method:ident, $f:ident, $atr:ident, $amethod:ident) => {
        impl $tr<Dual> for Dual {
            type Output = Dual;
            #[inline]
            fn $method(self, rhs: Dual) -> Dual {
                $f(self, rhs)
            }
        }
        impl $tr<f64> for Dual {
            type Output = Dual;
            #[inline]
            fn $method(self, rhs: f64) -> Dual {
                $f(self, rhs)
            }
        }
        impl $tr<Dual> for f64 {
            type Output = Dual;
            #[inline]
            fn $method(self, rhs: Dual) -> Dual {
                $f(self, rhs)
            }
        }
        impl $atr<Dual> for Dual {
            #[inline]
            fn $amethod(&mut self, rhs: Dual) {
                *self = $f(*self, rhs);
            }
        }
        impl $atr<f64> for Dual {
            #[inline]
            fn $amethod(&mut self, rhs: f64) {
                *self = $f(*self, rhs);
            }
        }
    };
}

dual_binop!(Add, add, add, AddAssign, add_assign);
dual_binop!(Sub, sub, sub, SubAssign, sub_assign);
dual_binop!(Mul, mul, mul, MulAssign, mul_assign);
dual_binop!(Div, div, div, DivAssign, div_assign);

impl Neg for Dual {
    type Output = Dual;
    #[inline]
    fn neg(self) -> Dual {
        neg(self)
    }
}

#[cfg(test)]
mod tests {
    use crate::math::DetMath;

    #[test]
    fn log10_constant_is_math_log_10() {
        assert_eq!(10.0_f64.dln(), std::f64::consts::LN_10);
    }
}
