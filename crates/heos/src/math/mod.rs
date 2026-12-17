//! Deterministic elementary functions: the same bits on every platform.
//!
//! `f64::exp`, `ln`, `powf`, `sin`, … are not correctly rounded, and Rust
//! lowers them to the platform C library (Apple libm, glibc, the MSVC UCRT;
//! on wasm32 the `libm` crate).  Each rounds a different set of arguments one
//! ulp apart, and OpenFLUME's Newton solves amplify such ulps (the chilldown
//! subcooled rows are chaotic: a 1e-15 perturbation moves a quench time by
//! seconds), so a published number would depend on the operating system it
//! was computed on.  Every non-correctly-rounded `f64` function in production
//! code of `openflume-heos`, `openflume-core` and `openflume-validation`
//! therefore goes through one of two portable families, chosen to reproduce
//! the reference each crate is verified against:
//!
//! * **C family** (this module, used by `openflume-heos`): what CoolProp
//!   evaluates in the `coolprop-wasm` reference build, i.e. emscripten's musl
//!   libm.  `exp`, `ln` and `pow` are musl's Arm optimized-routines, ported
//!   bit for bit on their non-FMA paths (`math/musl.rs`); the other functions are
//!   the `libm` crate, itself a Rust port of musl.
//! * **JavaScript family** ([`js`], re-exported as `openflume_core::math` and
//!   used by core and validation): V8's `Math.*` as Node on macOS arm64
//!   computed the TypeScript goldens, i.e. V8's fdlibm with clang's FMA
//!   contraction, ported with explicit fused multiply-adds.
//!
//! Both use only IEEE-exact operations (`+ − × ÷ √`, `fma`, bit
//! manipulation), so results are identical on every target.  The `libm` crate
//! is pinned to an exact version in the workspace `Cargo.toml` because a new
//! release may change an algorithm and with it the last bit of a result.
//! `clippy.toml` bans the `std` methods.  `docs/dev/verification-record.md`
//! ("Deterministic math") states the rule and its measured basis.
//!
//! `sqrt`, `abs`, `floor`, `ceil`, `round`, `trunc`, `%`, `mul_add` and the
//! arithmetic operators are IEEE-exact and stay on `std`.
//!
//! Call sites read `x.dexp()` ([`DetMath`]) or `math::exp(x)`; the two are
//! the same function.

pub mod js;
mod musl;
mod musl_data;

/// `eˣ` (musl, ≤ 0.511 ulp).
#[inline]
#[must_use]
pub fn exp(x: f64) -> f64 {
    musl::exp(x)
}

/// Natural logarithm (musl, ≤ 0.52 ulp).
#[inline]
#[must_use]
pub fn ln(x: f64) -> f64 {
    musl::log(x)
}

/// C99 `pow(x, y)` (musl, ≤ 0.54 ulp), with C semantics at the edges
/// (`pow(1, NaN) = 1`); JavaScript's are [`js::pow`].
#[inline]
#[must_use]
pub fn pow(x: f64, y: f64) -> f64 {
    musl::pow(x, y)
}

/// Base-10 logarithm (`libm::log10`).
#[inline]
#[must_use]
pub fn log10(x: f64) -> f64 {
    libm::log10(x)
}

/// Base-2 logarithm (`libm::log2`).
#[inline]
#[must_use]
pub fn log2(x: f64) -> f64 {
    libm::log2(x)
}

/// `2ˣ` (`libm::exp2`).
#[inline]
#[must_use]
pub fn exp2(x: f64) -> f64 {
    libm::exp2(x)
}

/// `ln(1 + x)` (`libm::log1p`).
#[inline]
#[must_use]
pub fn ln_1p(x: f64) -> f64 {
    libm::log1p(x)
}

/// `eˣ − 1` (`libm::expm1`).
#[inline]
#[must_use]
pub fn exp_m1(x: f64) -> f64 {
    libm::expm1(x)
}

/// `xⁿ` by binary powering with IEEE multiplications only, the algorithm of
/// compiler-rt's `__powidf2` that `f64::powi` usually lowers to.  `f64::powi`
/// itself is banned because its precision is documented as unspecified (LLVM
/// may expand or fold it differently per target and optimisation level).
#[inline]
#[must_use]
pub fn powi(x: f64, n: i32) -> f64 {
    let recip = n < 0;
    let mut b = n.unsigned_abs();
    let mut a = x;
    let mut r = 1.0;
    loop {
        if b & 1 != 0 {
            r *= a;
        }
        b /= 2;
        if b == 0 {
            break;
        }
        a *= a;
    }
    if recip { 1.0 / r } else { r }
}

/// `∛x` (`libm::cbrt`).
#[inline]
#[must_use]
pub fn cbrt(x: f64) -> f64 {
    libm::cbrt(x)
}

/// Sine (`libm::sin`).
#[inline]
#[must_use]
pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}

/// Cosine (`libm::cos`).
#[inline]
#[must_use]
pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}

/// Tangent (`libm::tan`).
#[inline]
#[must_use]
pub fn tan(x: f64) -> f64 {
    libm::tan(x)
}

/// Arcsine (`libm::asin`).
#[inline]
#[must_use]
pub fn asin(x: f64) -> f64 {
    libm::asin(x)
}

/// Arccosine (`libm::acos`).
#[inline]
#[must_use]
pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}

/// Arctangent (`libm::atan`).
#[inline]
#[must_use]
pub fn atan(x: f64) -> f64 {
    libm::atan(x)
}

/// `atan2(y, x)` (`libm::atan2`).
#[inline]
#[must_use]
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

/// Hyperbolic sine (`libm::sinh`).
#[inline]
#[must_use]
pub fn sinh(x: f64) -> f64 {
    libm::sinh(x)
}

/// Hyperbolic cosine (`libm::cosh`).
#[inline]
#[must_use]
pub fn cosh(x: f64) -> f64 {
    libm::cosh(x)
}

/// Hyperbolic tangent (`libm::tanh`).
#[inline]
#[must_use]
pub fn tanh(x: f64) -> f64 {
    libm::tanh(x)
}

/// Inverse hyperbolic sine (`libm::asinh`).
#[inline]
#[must_use]
pub fn asinh(x: f64) -> f64 {
    libm::asinh(x)
}

/// Inverse hyperbolic cosine (`libm::acosh`).
#[inline]
#[must_use]
pub fn acosh(x: f64) -> f64 {
    libm::acosh(x)
}

/// Inverse hyperbolic tangent (`libm::atanh`).
#[inline]
#[must_use]
pub fn atanh(x: f64) -> f64 {
    libm::atanh(x)
}

/// `√(x² + y²)` exactly as V8's `Math.hypot` computes it (Torque
/// `MathHypot`): scale by the larger magnitude, Kahan-sum the squares, take
/// the square root.  Only IEEE-exact operations, so it is deterministic, and
/// it reproduces V8 bit for bit (2·10⁶ random arguments), where `libm::hypot`
/// and the platform `hypot` differ from it on ~37 % of arguments.  Shared by
/// both families (no C-derived code calls `hypot`).
#[must_use]
pub fn hypot(x: f64, y: f64) -> f64 {
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let (x, y) = (x.abs(), y.abs());
    let max = if y > x { y } else { x };
    if max == 0.0 {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    let mut compensation = 0.0_f64;
    for v in [x, y] {
        let n = v / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

/// Declares the method-call spelling of a family for `f64` (`x.dexp()` for
/// `exp(x)`, …), so a port of `x.exp()` stays a one-token change.  The `d`
/// prefix is needed because inherent `f64` methods of the same name would
/// shadow the trait.
macro_rules! det_math_trait {
    () => {
        /// Method-call spelling of this module's functions for `f64`.
        pub trait DetMath: Copy {
            fn dexp(self) -> Self;
            fn dln(self) -> Self;
            fn dlog10(self) -> Self;
            fn dlog2(self) -> Self;
            fn dexp2(self) -> Self;
            fn dln_1p(self) -> Self;
            fn dexp_m1(self) -> Self;
            fn dpowf(self, y: Self) -> Self;
            fn dpowi(self, n: i32) -> Self;
            fn dcbrt(self) -> Self;
            fn dsin(self) -> Self;
            fn dcos(self) -> Self;
            fn dtan(self) -> Self;
            fn dasin(self) -> Self;
            fn dacos(self) -> Self;
            fn datan(self) -> Self;
            fn datan2(self, x: Self) -> Self;
            fn dsinh(self) -> Self;
            fn dcosh(self) -> Self;
            fn dtanh(self) -> Self;
            fn dasinh(self) -> Self;
            fn dacosh(self) -> Self;
            fn datanh(self) -> Self;
            fn dhypot(self, y: Self) -> Self;
        }

        impl DetMath for f64 {
            #[inline]
            fn dexp(self) -> f64 {
                exp(self)
            }
            #[inline]
            fn dln(self) -> f64 {
                ln(self)
            }
            #[inline]
            fn dlog10(self) -> f64 {
                log10(self)
            }
            #[inline]
            fn dlog2(self) -> f64 {
                log2(self)
            }
            #[inline]
            fn dexp2(self) -> f64 {
                exp2(self)
            }
            #[inline]
            fn dln_1p(self) -> f64 {
                ln_1p(self)
            }
            #[inline]
            fn dexp_m1(self) -> f64 {
                exp_m1(self)
            }
            #[inline]
            fn dpowf(self, y: f64) -> f64 {
                pow(self, y)
            }
            #[inline]
            fn dpowi(self, n: i32) -> f64 {
                powi(self, n)
            }
            #[inline]
            fn dcbrt(self) -> f64 {
                cbrt(self)
            }
            #[inline]
            fn dsin(self) -> f64 {
                sin(self)
            }
            #[inline]
            fn dcos(self) -> f64 {
                cos(self)
            }
            #[inline]
            fn dtan(self) -> f64 {
                tan(self)
            }
            #[inline]
            fn dasin(self) -> f64 {
                asin(self)
            }
            #[inline]
            fn dacos(self) -> f64 {
                acos(self)
            }
            #[inline]
            fn datan(self) -> f64 {
                atan(self)
            }
            #[inline]
            fn datan2(self, x: f64) -> f64 {
                atan2(self, x)
            }
            #[inline]
            fn dsinh(self) -> f64 {
                sinh(self)
            }
            #[inline]
            fn dcosh(self) -> f64 {
                cosh(self)
            }
            #[inline]
            fn dtanh(self) -> f64 {
                tanh(self)
            }
            #[inline]
            fn dasinh(self) -> f64 {
                asinh(self)
            }
            #[inline]
            fn dacosh(self) -> f64 {
                acosh(self)
            }
            #[inline]
            fn datanh(self) -> f64 {
                atanh(self)
            }
            #[inline]
            fn dhypot(self, y: f64) -> f64 {
                hypot(self, y)
            }
        }
    };
}
pub(crate) use det_math_trait;

det_math_trait!();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powi_matches_repeated_multiplication() {
        let x = 1.0000001_f64;
        assert_eq!(powi(x, 0), 1.0);
        assert_eq!(powi(x, 1), x);
        assert_eq!(powi(x, 2), x * x);
        assert_eq!(powi(x, 3), x * (x * x));
        assert_eq!(powi(x, 8), ((x * x) * (x * x)) * ((x * x) * (x * x)));
        assert_eq!(powi(x, -2), 1.0 / (x * x));
        assert_eq!(powi(2.0, -1022), f64::MIN_POSITIVE);
        assert_eq!(powi(10.0, i32::MIN), 0.0);
    }

    #[test]
    fn hypot_edges_follow_math_hypot() {
        assert_eq!(hypot(3.0, 4.0), 5.0);
        assert_eq!(hypot(-3.0, 0.0), 3.0);
        assert!(hypot(0.0, -0.0).is_sign_positive());
        assert_eq!(hypot(f64::NAN, f64::INFINITY), f64::INFINITY);
        assert!(hypot(f64::NAN, 1.0).is_nan());
        assert_eq!(hypot(1e300, 1e300), 1e300 * std::f64::consts::SQRT_2);
    }

    /// Bit patterns from the C sources (musl as compiled for wasm32, V8 as in
    /// Node 26 on macOS arm64) at arguments where the implementations of the
    /// two families, and the platform libms, round differently.  The full
    /// agreement runs (millions of arguments per function) are summarized in
    /// `docs/dev/verification-record.md`; these pin the ports and the `libm`
    /// version against regressions.
    #[test]
    fn family_reference_bits() {
        // musl
        assert_eq!(exp(0.30370370100000005), 1.3548675507093801);
        assert_eq!(
            pow(1.3440986205189378, 0.3034857494186003),
            1.0938984812483055
        );
        // V8 (Node's Math.*)
        assert_eq!(js::exp(-48.13620153735186), 1.2436932937955812e-21);
        assert_eq!(js::ln(0.7209694215049366), -0.32715855382411935);
        assert_eq!(js::sin(2.49099430748824), 0.605662631011161);
        assert_eq!(js::cos(-141.2454447584498), -0.9920442399332654);
        assert_eq!(js::tanh(-0.6095918701605332), -0.5438397419718279);
        assert_eq!(js::cbrt(-2.795239741662437e-17), -3.034867168625835e-6);
        assert_eq!(js::ln(1527941.3721883015).to_bits(), 4624205705567779390);
        assert_eq!(js::pow(1.0000000000000002, 2.0), 1.0000000000000004);
        // libm (C family)
        assert_eq!(sin(2.49099430748824), 0.6056626310111611);
    }
}
