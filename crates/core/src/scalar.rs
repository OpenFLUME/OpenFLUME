//! The `Scalar` abstraction: write residual code once, instantiate it for
//! plain values (`f64`) and for exact Jacobian columns ([`Dual`]).
//!
//! The TypeScript solver carries two parallel implementations of every
//! residual (`number` and `Dual`); the Rust port replaces them with one
//! function generic over [`Scalar`]:
//!
//! ```
//! use openflume_core::scalar::Scalar;
//! use openflume_core::dual::variable;
//!
//! fn dp<S: Scalar>(k: f64, mdot: S, rho: f64) -> S {
//!     // k·ṁ·|ṁ| / (2ρ)
//!     mdot * mdot.abs() * (k / (2.0 * rho))
//! }
//! assert_eq!(dp(2.0, 4.0_f64, 1.0), 16.0);
//! let d = dp(2.0, variable(4.0), 1.0);
//! assert_eq!((d.v, d.d), (16.0, 8.0));
//! ```
//!
//! # Writing generic code
//!
//! * `S op S` and `S op f64` work for `+ - * /` and the compound assignments.
//!   **`f64 op S` does not compile in generic code** (Rust cannot express
//!   "`f64: Mul<S>` for every `S: Scalar`" as an implied bound). Use
//!   `S::constant(2.0) - x`, [`Scalar::rsub`] / [`Scalar::rdiv`], or reorder
//!   (`x * 2.0`). On concrete [`Dual`] values `2.0 - x` works.
//! * Branch on [`Scalar::value`] (`if mdot.value() > 0.0`), never on the
//!   scalar itself: only the primal value drives control flow, which is what
//!   the TS dual code does with `.v`.
//! * **Use `js_max` / `js_min` / `js_clamp`, not `max`/`min`/`clamp`.** See the
//!   pitfall below.
//!
//! # Pitfall: `f64::max` is not `Math.max`
//!
//! `Math.max(NaN, 1)` is `NaN`; `f64::max(NAN, 1.0)` is `1.0`. A TS
//! `Math.max`/`Math.min` therefore must **not** be ported to `.max()`/`.min()`:
//! a failed property evaluation that produced NaN would be silently replaced by
//! the other operand. Likewise `f64::clamp` panics when `lo > hi` and
//! `f64::round` rounds half away from zero (`Math.round` rounds half up).
//! Use [`js_max`], [`js_min`], [`js_clamp`], [`js_round`] and [`js_pow`] from
//! [`crate::js_compat`] for `f64`, and the `js_*` methods of this trait for
//! generic `S`. Rust's `%` on floats equals JS `%` (C `fmod`) and is safe.
//!
//! # `f64` vs `Dual` behaviour at domain edges
//!
//! The two implementations reproduce the TypeScript behaviour of the path they
//! replace, which differ at domain edges (inherited from `dual.ts` and from
//! `Math.*`). Values agree everywhere both are finite and in-domain.
//!
//! | operation        | `f64` (= JS `Math`/operators)      | `Dual` (= `dual.ts`)               |
//! | ---------------- | ---------------------------------- | ---------------------------------- |
//! | `x / 0`          | IEEE (`±∞`, `0/0 = NaN`)           | `±∞` by sign of `x` (`+∞` at 0), `d = 0` |
//! | `sqrt(x ≤ 0)`    | `0` at 0, `NaN` below              | `{0, 0}`                           |
//! | `ln`/`log10(x ≤ 0)` | `-∞` at 0, `NaN` below          | `{-∞, 0}`                          |
//! | `pow` base ≤ 0 or non-finite result | JS `Math.pow` | finite value (`0` if non-finite), `d = 0` |
//! | `abs(0)`         | `0`                                | `{0, 0}` (subgradient 0)           |
//! | `js_max/min` tie | exact JS (`NaN` propagates)        | tie ⇒ `d = (da + db)/2`; a NaN operand falls to the tie branch (`av`) as in `dual.ts` |
//!
//! [`js_max`]: crate::js_compat::js_max
//! [`js_min`]: crate::js_compat::js_min
//! [`js_clamp`]: crate::js_compat::js_clamp
//! [`js_round`]: crate::js_compat::js_round
//! [`js_pow`]: crate::js_compat::js_pow

use crate::dual::{self, Dual};
use crate::js_compat::{js_clamp, js_max, js_min, js_pow, js_sign};
use crate::math;
use crate::math::DetMath;
use std::fmt::Debug;
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// A real number that may carry a derivative: `f64` or [`Dual`].
pub trait Scalar:
    Copy
    + Debug
    + Default
    + PartialEq
    + Send
    + Sync
    + 'static
    + From<f64>
    + Neg<Output = Self>
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Add<f64, Output = Self>
    + Sub<f64, Output = Self>
    + Mul<f64, Output = Self>
    + Div<f64, Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign
    + DivAssign
    + AddAssign<f64>
    + SubAssign<f64>
    + MulAssign<f64>
    + DivAssign<f64>
{
    /// True for types that carry a derivative (`Dual`); lets generic code skip
    /// work that only matters for exact Jacobians.
    const HAS_DERIVATIVE: bool;

    /// A constant (zero derivative); `dual.ts: constant`.
    fn constant(x: f64) -> Self;

    /// Alias of [`Scalar::constant`].
    #[inline]
    fn from_f64(x: f64) -> Self {
        Self::constant(x)
    }

    /// The primal value (`dual.ts: value`).
    fn value(self) -> f64;

    /// The derivative with respect to the seeded input; `0` for `f64`.
    fn derivative(self) -> f64;

    /// `lhs - self` for a plain-number left operand.
    #[inline]
    fn rsub(self, lhs: f64) -> Self {
        Self::constant(lhs) - self
    }

    /// `lhs / self` for a plain-number left operand.
    #[inline]
    fn rdiv(self, lhs: f64) -> Self {
        Self::constant(lhs) / self
    }

    fn sqrt(self) -> Self;
    fn abs(self) -> Self;
    fn exp(self) -> Self;
    /// Natural logarithm (`Math.log`, `dual.ts: log`).
    fn ln(self) -> Self;
    fn log10(self) -> Self;
    /// `Math.pow(self, e)` with a scalar exponent (derivative w.r.t. both).
    fn powf(self, e: Self) -> Self;
    /// `Math.pow(self, e)` with a constant exponent.
    #[inline]
    fn powc(self, e: f64) -> Self {
        self.powf(Self::constant(e))
    }
    /// `Math.pow(self, n)` with an integer exponent. Goes through `pow`, not
    /// repeated multiplication, to keep the TS domain-edge behaviour.
    #[inline]
    fn powi(self, n: i32) -> Self {
        self.powc(f64::from(n))
    }
    /// `x²`; `dual.ts: sqr`.
    fn sqr(self) -> Self;
    /// `1/self` (through `div`, so `Dual` keeps its divide-by-zero rule).
    #[inline]
    fn recip(self) -> Self {
        Self::constant(1.0) / self
    }
    fn sin(self) -> Self;
    fn cos(self) -> Self;
    fn tan(self) -> Self;
    fn atan(self) -> Self;
    /// `Math.atan2(self, x)` (`self` is y).
    fn atan2(self, x: Self) -> Self;
    fn tanh(self) -> Self;
    /// `Math.hypot(self, other)`.
    fn hypot(self, other: Self) -> Self;
    /// `Math.sign`; derivative 0 everywhere.
    fn sign(self) -> Self;
    /// `Math.floor`; derivative 0.
    fn floor(self) -> Self;
    /// `Math.ceil`; derivative 0.
    fn ceil(self) -> Self;

    /// `Math.max(self, other)` (NaN-propagating for `f64`; average-subgradient
    /// tie rule for `Dual`). **Use instead of `f64::max`.**
    fn js_max(self, other: Self) -> Self;
    /// `Math.min(self, other)`. **Use instead of `f64::min`.**
    fn js_min(self, other: Self) -> Self;
    /// `Math.min(Math.max(self, lo), hi)`. **Use instead of `f64::clamp`.**
    #[inline]
    fn js_clamp(self, lo: Self, hi: Self) -> Self {
        self.js_max(lo).js_min(hi)
    }
}

impl Scalar for f64 {
    const HAS_DERIVATIVE: bool = false;

    #[inline]
    fn constant(x: f64) -> f64 {
        x
    }
    #[inline]
    fn value(self) -> f64 {
        self
    }
    #[inline]
    fn derivative(self) -> f64 {
        0.0
    }
    #[inline]
    fn sqrt(self) -> f64 {
        f64::sqrt(self)
    }
    #[inline]
    fn abs(self) -> f64 {
        f64::abs(self)
    }
    #[inline]
    fn exp(self) -> f64 {
        math::exp(self)
    }
    #[inline]
    fn ln(self) -> f64 {
        math::ln(self)
    }
    #[inline]
    fn log10(self) -> f64 {
        math::log10(self)
    }
    #[inline]
    fn powf(self, e: f64) -> f64 {
        js_pow(self, e)
    }
    #[inline]
    fn sqr(self) -> f64 {
        self * self
    }
    #[inline]
    fn sin(self) -> f64 {
        math::sin(self)
    }
    #[inline]
    fn cos(self) -> f64 {
        math::cos(self)
    }
    #[inline]
    fn tan(self) -> f64 {
        math::tan(self)
    }
    #[inline]
    fn atan(self) -> f64 {
        math::atan(self)
    }
    #[inline]
    fn atan2(self, x: f64) -> f64 {
        math::atan2(self, x)
    }
    #[inline]
    fn tanh(self) -> f64 {
        math::tanh(self)
    }
    #[inline]
    fn hypot(self, other: f64) -> f64 {
        math::hypot(self, other)
    }
    #[inline]
    fn sign(self) -> f64 {
        js_sign(self)
    }
    #[inline]
    fn floor(self) -> f64 {
        f64::floor(self)
    }
    #[inline]
    fn ceil(self) -> f64 {
        f64::ceil(self)
    }
    #[inline]
    fn js_max(self, other: f64) -> f64 {
        js_max(self, other)
    }
    #[inline]
    fn js_min(self, other: f64) -> f64 {
        js_min(self, other)
    }
    #[inline]
    fn js_clamp(self, lo: f64, hi: f64) -> f64 {
        js_clamp(self, lo, hi)
    }
}

impl Scalar for Dual {
    const HAS_DERIVATIVE: bool = true;

    #[inline]
    fn constant(x: f64) -> Dual {
        dual::constant(x)
    }
    #[inline]
    fn value(self) -> f64 {
        self.v
    }
    #[inline]
    fn derivative(self) -> f64 {
        self.d
    }
    #[inline]
    fn sqrt(self) -> Dual {
        dual::sqrt(self)
    }
    #[inline]
    fn abs(self) -> Dual {
        dual::abs(self)
    }
    #[inline]
    fn exp(self) -> Dual {
        dual::exp(self)
    }
    #[inline]
    fn ln(self) -> Dual {
        dual::log(self)
    }
    #[inline]
    fn log10(self) -> Dual {
        dual::log10(self)
    }
    #[inline]
    fn powf(self, e: Dual) -> Dual {
        dual::pow(self, e)
    }
    #[inline]
    fn sqr(self) -> Dual {
        dual::sqr(self)
    }
    // The functions below have no counterpart in dual.ts (the TS dual path
    // never needed them); plain chain rule, no domain-edge special cases.
    #[inline]
    fn sin(self) -> Dual {
        Dual::new(self.v.dsin(), self.d * self.v.dcos())
    }
    #[inline]
    fn cos(self) -> Dual {
        Dual::new(self.v.dcos(), -self.d * self.v.dsin())
    }
    #[inline]
    fn tan(self) -> Dual {
        let t = self.v.dtan();
        Dual::new(t, self.d * (1.0 + t * t))
    }
    #[inline]
    fn atan(self) -> Dual {
        Dual::new(self.v.datan(), self.d / (1.0 + self.v * self.v))
    }
    fn atan2(self, x: Dual) -> Dual {
        let den = self.v * self.v + x.v * x.v;
        let d = if den == 0.0 {
            0.0
        } else {
            (x.v * self.d - self.v * x.d) / den
        };
        Dual::new(self.v.datan2(x.v), d)
    }
    #[inline]
    fn tanh(self) -> Dual {
        dual::tanh(self)
    }
    fn hypot(self, other: Dual) -> Dual {
        let v = self.v.dhypot(other.v);
        let d = if v == 0.0 {
            0.0
        } else {
            (self.v * self.d + other.v * other.d) / v
        };
        Dual::new(v, d)
    }
    #[inline]
    fn sign(self) -> Dual {
        Dual::new(js_sign(self.v), 0.0)
    }
    #[inline]
    fn floor(self) -> Dual {
        Dual::new(self.v.floor(), 0.0)
    }
    #[inline]
    fn ceil(self) -> Dual {
        Dual::new(self.v.ceil(), 0.0)
    }
    #[inline]
    fn js_max(self, other: Dual) -> Dual {
        dual::max(self, other)
    }
    #[inline]
    fn js_min(self, other: Dual) -> Dual {
        dual::min(self, other)
    }
}
