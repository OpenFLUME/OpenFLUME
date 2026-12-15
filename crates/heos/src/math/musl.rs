//! `exp`, `log` and `pow` of musl libc (`src/math/{exp,log,pow}.c`, Arm
//! optimized-routines, MIT, Copyright (c) 2018 Arm Limited), ported line by
//! line on their non-FMA paths (`__FP_FAST_FMA` undefined), which is what
//! emscripten compiles for wasm32 and so what the `coolprop-wasm` reference
//! build of CoolProp evaluates.  The non-FMA paths use only IEEE-exact
//! operations, so the results are the same on every target.  Worst-case
//! errors (musl): `exp` 0.511 ulp, `log` 0.52 ulp, `pow` 0.54 ulp.
//!
//! `WANT_ROUNDING` is 1 and `TOINT_INTRINSICS` 0 as in musl's generic build;
//! the floating-point exception side effects (`fp_barrier`,
//! `fp_force_eval`) have no counterpart in Rust and are omitted.

// A line-by-line port: constants, NaN-producing `x - x` and loop shapes are
// kept as in the C source so the two can be compared statement by statement.
#![allow(
    clippy::approx_constant,
    clippy::assign_op_pattern,
    clippy::eq_op,
    clippy::explicit_counter_loop,
    clippy::zero_divided_by_zero
)]

use super::musl_data::*;

#[inline(always)]
fn f(b: u64) -> f64 {
    f64::from_bits(b)
}

#[inline(always)]
fn top12(x: f64) -> u32 {
    (x.to_bits() >> 52) as u32
}

// __math_oflow / __math_uflow / __math_invalid / __math_divzero.
fn oflow(sign: u32) -> f64 {
    let y = if sign != 0 {
        -f(0x7000000000000000)
    } else {
        f(0x7000000000000000)
    };
    y * f(0x7000000000000000)
}
fn uflow(sign: u32) -> f64 {
    let y = if sign != 0 {
        -f(0x1000000000000000)
    } else {
        f(0x1000000000000000)
    };
    y * f(0x1000000000000000)
}
fn invalid(x: f64) -> f64 {
    (x - x) / (x - x)
}

const EXP_TABLE_BITS: u32 = 7;
const EXP_N: u64 = 1 << EXP_TABLE_BITS;

/// `specialcase` of `exp.c` (`exp_inline` in `pow.c` has the sign-aware
/// variant, [`specialcase_signed`]).
fn exp_specialcase(tmp: f64, sbits: u64, ki: u64) -> f64 {
    if ki & 0x8000_0000 == 0 {
        // k > 0, the exponent of scale might have overflowed by <= 460.
        let sbits = sbits.wrapping_sub(1009u64 << 52);
        let scale = f(sbits);
        return f(0x7f00000000000000) * (scale + scale * tmp); // 0x1p1009
    }
    // k < 0, need special care in the subnormal range.
    let sbits = sbits.wrapping_add(1022u64 << 52);
    let scale = f(sbits);
    let mut y = scale + scale * tmp;
    if y < 1.0 {
        let mut lo = scale - y + scale * tmp;
        let hi = 1.0 + y;
        lo = 1.0 - hi + y + lo;
        y = (hi + lo) - 1.0;
        if y == 0.0 {
            y = 0.0;
        }
    }
    f(0x0010000000000000) * y // 0x1p-1022
}

/// musl `exp`.
pub fn exp(x: f64) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(top12(f(0x3c90000000000000)))
        >= top12(512.0).wrapping_sub(top12(f(0x3c90000000000000)))
    {
        if abstop.wrapping_sub(top12(f(0x3c90000000000000))) >= 0x8000_0000 {
            // Tiny x (0 included).
            return 1.0 + x;
        }
        if abstop >= top12(1024.0) {
            if x.to_bits() == f64::NEG_INFINITY.to_bits() {
                return 0.0;
            }
            if abstop >= top12(f64::INFINITY) {
                return 1.0 + x;
            }
            return if x.to_bits() >> 63 != 0 {
                uflow(0)
            } else {
                oflow(0)
            };
        }
        // Large x is special cased below.
        abstop = 0;
    }
    let z = f(EXP_INVLN2N) * x;
    let mut kd = z + f(EXP_SHIFT);
    let ki = kd.to_bits();
    kd -= f(EXP_SHIFT);
    let r = x + kd * f(EXP_NEGLN2HIN) + kd * f(EXP_NEGLN2LON);
    let idx = (2 * (ki % EXP_N)) as usize;
    let top = ki << (52 - EXP_TABLE_BITS);
    let tail = f(EXP_TAB[idx]);
    let sbits = EXP_TAB[idx + 1].wrapping_add(top);
    let r2 = r * r;
    let (c2, c3, c4, c5) = (
        f(EXP_POLY[0]),
        f(EXP_POLY[1]),
        f(EXP_POLY[2]),
        f(EXP_POLY[3]),
    );
    let tmp = tail + r + r2 * (c2 + r * c3) + r2 * r2 * (c4 + r * c5);
    if abstop == 0 {
        return exp_specialcase(tmp, sbits, ki);
    }
    let scale = f(sbits);
    scale + scale * tmp
}

const LOG_TABLE_BITS: u32 = 7;
const LOG_N: u64 = 1 << LOG_TABLE_BITS;

/// musl `log`.
pub fn log(x: f64) -> f64 {
    const OFF: u64 = 0x3fe6000000000000;
    let mut ix = x.to_bits();
    let top = (ix >> 48) as u32;
    let lo_b = (1.0 - f(0x3fb0000000000000)).to_bits(); // 1.0 - 0x1p-4
    let hi_b = (1.0 + f(0x3fb0900000000000)).to_bits(); // 1.0 + 0x1.09p-4
    let b = |i: usize| f(LOG_POLY1[i]);
    let a = |i: usize| f(LOG_POLY[i]);
    if ix.wrapping_sub(lo_b) < hi_b.wrapping_sub(lo_b) {
        // Close to 1.0.
        if ix == 1.0f64.to_bits() {
            return 0.0;
        }
        let r = x - 1.0;
        let r2 = r * r;
        let r3 = r * r2;
        let mut y = r3
            * (b(1)
                + r * b(2)
                + r2 * b(3)
                + r3 * (b(4)
                    + r * b(5)
                    + r2 * b(6)
                    + r3 * (b(7) + r * b(8) + r2 * b(9) + r3 * b(10))));
        let mut w = r * f(0x41a0000000000000); // 0x1p27
        let rhi = r + w - w;
        let rlo = r - rhi;
        w = rhi * rhi * b(0); // B[0] == -0.5
        let hi = r + w;
        let mut lo = r - hi + w;
        lo += b(0) * rlo * (rhi + r);
        y += lo;
        y += hi;
        return y;
    }
    if top.wrapping_sub(0x0010) >= 0x7ff0 - 0x0010 {
        // x < 0x1p-1022 or inf or nan.
        if ix.wrapping_mul(2) == 0 {
            return f64::NEG_INFINITY;
        }
        if ix == f64::INFINITY.to_bits() {
            return x;
        }
        if (top & 0x8000) != 0 || (top & 0x7ff0) == 0x7ff0 {
            return invalid(x);
        }
        // Subnormal: normalize.
        ix = (x * f(0x4330000000000000)).to_bits(); // 0x1p52
        ix = ix.wrapping_sub(52u64 << 52);
    }
    let tmp = ix.wrapping_sub(OFF);
    let i = ((tmp >> (52 - LOG_TABLE_BITS)) % LOG_N) as usize;
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let invc = f(LOG_TAB[2 * i]);
    let logc = f(LOG_TAB[2 * i + 1]);
    let z = f(iz);
    let r = (z - f(LOG_TAB2[2 * i]) - f(LOG_TAB2[2 * i + 1])) * invc;
    let kd = k as f64;
    let w = kd * f(LOG_LN2HI) + logc;
    let hi = w + r;
    let lo = w - hi + r + kd * f(LOG_LN2LO);
    let r2 = r * r;
    lo + r2 * a(0) + r * r2 * (a(1) + r * a(2) + r2 * (a(3) + r * a(4))) + hi
}

const POW_LOG_TABLE_BITS: u32 = 7;
const POW_N: u64 = 1 << POW_LOG_TABLE_BITS;
const SIGN_BIAS: u32 = 0x800 << EXP_TABLE_BITS;

/// `log_inline` of `pow.c`: `log(x)` as `hi + tail`.
fn pow_log_inline(ix: u64) -> (f64, f64) {
    const OFF: u64 = 0x3fe6955500000000;
    let a = |i: usize| f(POW_POLY[i]);
    let tmp = ix.wrapping_sub(OFF);
    let i = ((tmp >> (52 - POW_LOG_TABLE_BITS)) % POW_N) as usize;
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let z = f(iz);
    let kd = k as f64;
    let invc = f(POW_TAB[3 * i]);
    let logc = f(POW_TAB[3 * i + 1]);
    let logctail = f(POW_TAB[3 * i + 2]);
    // Split z such that rhi, rlo and rhi*rhi are exact and |rlo| <= |r|.
    let zhi = f(iz.wrapping_add(1u64 << 31) & (u64::MAX << 32));
    let zlo = z - zhi;
    let rhi = zhi * invc - 1.0;
    let rlo = zlo * invc;
    let r = rhi + rlo;
    let t1 = kd * f(POW_LN2HI) + logc;
    let t2 = t1 + r;
    let lo1 = kd * f(POW_LN2LO) + logctail;
    let lo2 = t1 - t2 + r;
    let ar = a(0) * r;
    let ar2 = r * ar;
    let ar3 = r * ar2;
    let arhi = a(0) * rhi;
    let arhi2 = rhi * arhi;
    let hi = t2 + arhi2;
    let lo3 = rlo * (ar + arhi);
    let lo4 = t2 - hi + arhi2;
    let p = ar3 * (a(1) + r * a(2) + ar2 * (a(3) + r * a(4) + ar2 * (a(5) + r * a(6))));
    let lo = lo1 + lo2 + lo3 + lo4 + p;
    let y = hi + lo;
    let tail = hi - y + lo;
    (y, tail)
}

/// `specialcase` of `pow.c` (signed scale).
fn specialcase_signed(tmp: f64, sbits: u64, ki: u64) -> f64 {
    if ki & 0x8000_0000 == 0 {
        let sbits = sbits.wrapping_sub(1009u64 << 52);
        let scale = f(sbits);
        return f(0x7f00000000000000) * (scale + scale * tmp);
    }
    let sbits = sbits.wrapping_add(1022u64 << 52);
    let scale = f(sbits);
    let mut y = scale + scale * tmp;
    if y.abs() < 1.0 {
        let one = if y < 0.0 { -1.0 } else { 1.0 };
        let mut lo = scale - y + scale * tmp;
        let hi = one + y;
        lo = one - hi + y + lo;
        y = (hi + lo) - one;
        if y == 0.0 {
            y = f(sbits & 0x8000_0000_0000_0000);
        }
    }
    f(0x0010000000000000) * y
}

/// `exp_inline` of `pow.c`: `sign · exp(x + xtail)`.
fn pow_exp_inline(x: f64, xtail: f64, sign_bias: u32) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(top12(f(0x3c90000000000000)))
        >= top12(512.0).wrapping_sub(top12(f(0x3c90000000000000)))
    {
        if abstop.wrapping_sub(top12(f(0x3c90000000000000))) >= 0x8000_0000 {
            let one = 1.0 + x;
            return if sign_bias != 0 { -one } else { one };
        }
        if abstop >= top12(1024.0) {
            return if x.to_bits() >> 63 != 0 {
                uflow(sign_bias)
            } else {
                oflow(sign_bias)
            };
        }
        abstop = 0;
    }
    let z = f(EXP_INVLN2N) * x;
    let mut kd = z + f(EXP_SHIFT);
    let ki = kd.to_bits();
    kd -= f(EXP_SHIFT);
    let mut r = x + kd * f(EXP_NEGLN2HIN) + kd * f(EXP_NEGLN2LON);
    r += xtail;
    let idx = (2 * (ki % EXP_N)) as usize;
    let top = ki.wrapping_add(u64::from(sign_bias)) << (52 - EXP_TABLE_BITS);
    let tail = f(EXP_TAB[idx]);
    let sbits = EXP_TAB[idx + 1].wrapping_add(top);
    let r2 = r * r;
    let (c2, c3, c4, c5) = (
        f(EXP_POLY[0]),
        f(EXP_POLY[1]),
        f(EXP_POLY[2]),
        f(EXP_POLY[3]),
    );
    let tmp = tail + r + r2 * (c2 + r * c3) + r2 * r2 * (c4 + r * c5);
    if abstop == 0 {
        return specialcase_signed(tmp, sbits, ki);
    }
    let scale = f(sbits);
    scale + scale * tmp
}

/// 0 if not an integer, 1 if odd, 2 if even (`iy` finite, non-zero).
fn checkint(iy: u64) -> u32 {
    let e = (iy >> 52 & 0x7ff) as i32;
    if e < 0x3ff {
        return 0;
    }
    if e > 0x3ff + 52 {
        return 2;
    }
    if iy & ((1u64 << (0x3ff + 52 - e)) - 1) != 0 {
        return 0;
    }
    if iy & (1u64 << (0x3ff + 52 - e)) != 0 {
        return 1;
    }
    2
}

fn zeroinfnan(i: u64) -> bool {
    i.wrapping_mul(2).wrapping_sub(1) >= (f64::INFINITY.to_bits() * 2).wrapping_sub(1)
}

/// musl `pow` (C99 semantics at the edges).
pub fn pow(x: f64, y: f64) -> f64 {
    let mut sign_bias = 0;
    let mut ix = x.to_bits();
    let iy = y.to_bits();
    let mut topx = top12(x);
    let topy = top12(y);
    let inf2 = 2 * f64::INFINITY.to_bits();
    let one = 1.0f64.to_bits();
    if topx.wrapping_sub(0x001) >= 0x7ff - 0x001
        || (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be
    {
        if zeroinfnan(iy) {
            if iy.wrapping_mul(2) == 0 {
                // musl's `issignaling_inline` is 0 without WANT_SNAN.
                return 1.0;
            }
            if ix == one {
                return 1.0;
            }
            if ix.wrapping_mul(2) > inf2 || iy.wrapping_mul(2) > inf2 {
                return x + y;
            }
            if ix.wrapping_mul(2) == 2 * one {
                return 1.0;
            }
            if (ix.wrapping_mul(2) < 2 * one) == (iy >> 63 == 0) {
                return 0.0; // |x|<1 && y==inf or |x|>1 && y==-inf.
            }
            return y * y;
        }
        if zeroinfnan(ix) {
            let mut x2 = x * x;
            if ix >> 63 != 0 && checkint(iy) == 1 {
                x2 = -x2;
            }
            return if iy >> 63 != 0 { 1.0 / x2 } else { x2 };
        }
        // Here x and y are non-zero finite.
        if ix >> 63 != 0 {
            let yint = checkint(iy);
            if yint == 0 {
                return invalid(x);
            }
            if yint == 1 {
                sign_bias = SIGN_BIAS;
            }
            ix &= 0x7fff_ffff_ffff_ffff;
            topx &= 0x7ff;
        }
        if (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be {
            if ix == one {
                return 1.0;
            }
            if (topy & 0x7ff) < 0x3be {
                // |y| < 2^-65, x^y ~= 1 + y*log(x).
                return if ix > one { 1.0 + y } else { 1.0 - y };
            }
            return if (ix > one) == (topy < 0x800) {
                oflow(0)
            } else {
                uflow(0)
            };
        }
        if topx == 0 {
            // Normalize subnormal x so exponent becomes negative.
            ix = (x * f(0x4330000000000000)).to_bits();
            ix &= 0x7fff_ffff_ffff_ffff;
            ix = ix.wrapping_sub(52u64 << 52);
        }
    }
    let (hi, lo) = pow_log_inline(ix);
    let yhi = f(iy & (u64::MAX << 27));
    let ylo = y - yhi;
    let lhi = f(hi.to_bits() & (u64::MAX << 27));
    let llo = hi - lhi + lo;
    let ehi = yhi * lhi;
    let elo = ylo * lhi + y * llo;
    pow_exp_inline(ehi, elo, sign_bias)
}
