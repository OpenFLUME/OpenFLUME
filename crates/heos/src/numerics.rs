//! Numerical helpers and 1-D solvers ported from CoolProp `CPnumerics.cpp`,
//! `Solvers.cpp` and boost's TOMS 748 (`toms748_solve.hpp`).  Iteration caps,
//! tolerances and the exact operation order are kept so that iterates follow
//! CoolProp's path.

use crate::error::{HeosError, Result};
use crate::math::DetMath;

pub(crate) const HUGE: f64 = f64::INFINITY;
pub(crate) const DBL_EPSILON: f64 = f64::EPSILON;

/// CoolProp `ValidNumber`: finite (NaN and ±inf are invalid).
#[inline]
pub(crate) fn valid(x: f64) -> bool {
    (-f64::MAX..=f64::MAX).contains(&x)
}

/// CoolProp `powInt`: repeated multiplication (NOT `f64::powi`, which may
/// round differently).
pub(crate) fn pow_int(x: f64, y: i32) -> f64 {
    if y == 0 {
        return 1.0;
    }
    let (x_in, y_in) = if y < 0 { (1.0 / x, -y) } else { (x, y) };
    if y_in == 1 {
        return x_in;
    }
    let mut product = x_in;
    for _ in 1..y_in {
        product *= x_in;
    }
    product
}

#[inline]
pub(crate) fn pow2(x: f64) -> f64 {
    x * x
}
#[inline]
pub(crate) fn pow3(x: f64) -> f64 {
    pow2(x) * x
}
#[inline]
pub(crate) fn pow4(x: f64) -> f64 {
    pow2(x) * pow2(x)
}

#[inline]
pub(crate) fn is_in_closed_range(x1: f64, x2: f64, x: f64) -> bool {
    x >= x1.min(x2) && x <= x1.max(x2)
}

/// CoolProp `solve_cubic`: 0 = a x^3 + b x^2 + c x + d.
pub(crate) fn solve_cubic(a: f64, b: f64, c: f64, d: f64) -> (usize, f64, f64, f64) {
    if a.abs() < 10.0 * DBL_EPSILON {
        if b.abs() < 10.0 * DBL_EPSILON {
            return (1, -d / c, f64::NAN, f64::NAN);
        }
        let x0 = (-c + (c * c - 4.0 * b * d).sqrt()) / (2.0 * b);
        let x1 = (-c - (c * c - 4.0 * b * d).sqrt()) / (2.0 * b);
        return (2, x0, x1, f64::NAN);
    }
    let delta = 18.0 * a * b * c * d - 4.0 * b * b * b * d + b * b * c * c
        - 4.0 * a * c * c * c
        - 27.0 * a * a * d * d;
    let p = (3.0 * a * c - b * b) / (3.0 * a * a);
    let q = (2.0 * b * b * b - 9.0 * a * b * c + 27.0 * a * a * d) / (27.0 * a * a * a);
    if delta < 0.0 {
        let t0 = if 4.0 * p * p * p + 27.0 * q * q > 0.0 && p < 0.0 {
            -2.0 * q.abs() / q
                * (-p / 3.0).sqrt()
                * (1.0 / 3.0 * (-3.0 * q.abs() / (2.0 * p) * (-3.0 / p).sqrt()).dacosh()).dcosh()
        } else {
            -2.0 * (p / 3.0).sqrt()
                * (1.0 / 3.0 * (3.0 * q / (2.0 * p) * (3.0 / p).sqrt()).dasinh()).dsinh()
        };
        let x = t0 - b / (3.0 * a);
        (1, x, x, x)
    } else {
        let arg = 1.0 / 3.0 * (3.0 * q / (2.0 * p) * (-3.0 / p).sqrt()).dacos();
        let m = 2.0 * (-p / 3.0).sqrt();
        let pi = std::f64::consts::PI;
        let t0 = m * (arg - 0.0 * 2.0 * pi / 3.0).dcos();
        let t1 = m * (arg - 1.0 * 2.0 * pi / 3.0).dcos();
        let t2 = m * (arg - 2.0 * 2.0 * pi / 3.0).dcos();
        (
            3,
            t0 - b / (3.0 * a),
            t1 - b / (3.0 * a),
            t2 - b / (3.0 * a),
        )
    }
}

/// A residual function for the 1-D solvers (CoolProp `FuncWrapper1D` and
/// its derivative-providing subclasses).
pub(crate) trait Resid1D {
    fn call(&mut self, x: f64) -> Result<f64>;
    fn deriv(&mut self, _x: f64) -> Result<f64> {
        Ok(HUGE)
    }
    fn second_deriv(&mut self, _x: f64) -> Result<f64> {
        Ok(HUGE)
    }
    fn third_deriv(&mut self, _x: f64) -> Result<f64> {
        Ok(HUGE)
    }
    fn input_not_in_range(&self, _x: f64) -> bool {
        false
    }
}

/// Adapter so plain closures can be used where only `call` is needed.
pub(crate) struct Fn1<F>(pub F);
impl<F: FnMut(f64) -> Result<f64>> Resid1D for Fn1<F> {
    fn call(&mut self, x: f64) -> Result<f64> {
        (self.0)(x)
    }
}

fn sol(msg: impl Into<String>) -> HeosError {
    HeosError::Solution(msg.into())
}
fn val(msg: impl Into<String>) -> HeosError {
    HeosError::Value(msg.into())
}

/// Brent's method (CoolProp `Brent`).
pub(crate) fn brent(
    f: &mut dyn Resid1D,
    mut a: f64,
    mut b: f64,
    macheps: f64,
    t: f64,
    maxiter: i32,
) -> Result<f64> {
    let mut fa = f.call(a)?;
    let mut fb = f.call(b)?;
    if fb.abs() < t {
        return Ok(b);
    }
    if !valid(fb) {
        return Err(val(format!(
            "Brent's method f(b) is NAN for b = {b}, other input was a = {a}"
        )));
    }
    if fa.abs() < t {
        return Ok(a);
    }
    if !valid(fa) {
        return Err(val(format!(
            "Brent's method f(a) is NAN for a = {a}, other input was b = {b}"
        )));
    }
    if fa * fb > 0.0 {
        return Err(val(format!(
            "Inputs in Brent [{a:.6},{b:.6}] do not bracket the root.  Function values are [{fa:.6},{fb:.6}]"
        )));
    }
    let mut c = a;
    let mut fc = fa;
    let mut iter = 1;
    if fc.abs() < fb.abs() {
        a = b;
        b = c;
        c = a;
        fa = fb;
        fb = fc;
        fc = fa;
    }
    let mut d = b - a;
    let mut e = b - a;
    let mut m = 0.5 * (c - b);
    let mut tol = 2.0 * macheps * b.abs() + t;
    while m.abs() > tol && fb != 0.0 {
        if e.abs() < tol || fa.abs() <= fb.abs() {
            m = 0.5 * (c - b);
            d = m;
            e = m;
        } else {
            let mut s = fb / fa;
            let mut p;
            let mut q;
            if a == c {
                p = 2.0 * m * s;
                q = 1.0 - s;
            } else {
                q = fa / fc;
                let r = fb / fc;
                m = 0.5 * (c - b);
                p = s * (2.0 * m * q * (q - r) - (b - a) * (r - 1.0));
                q = (q - 1.0) * (r - 1.0) * (s - 1.0);
            }
            if p > 0.0 {
                q = -q;
            } else {
                p = -p;
            }
            s = e;
            e = d;
            m = 0.5 * (c - b);
            if 2.0 * p < 3.0 * m * q - (tol * q).abs() || p < (0.5 * s * q).abs() {
                d = p / q;
            } else {
                m = 0.5 * (c - b);
                d = m;
                e = m;
            }
        }
        a = b;
        fa = fb;
        if d.abs() > tol {
            b += d;
        } else if m > 0.0 {
            b += tol;
        } else {
            b += -tol;
        }
        fb = f.call(b)?;
        if !valid(fb) {
            return Err(val(format!("Brent's method f(t) is NAN for t = {b}")));
        }
        if fb.abs() < macheps {
            return Ok(b);
        }
        if fb * fc > 0.0 {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            a = b;
            b = c;
            c = a;
            fa = fb;
            fb = fc;
            fc = fa;
        }
        m = 0.5 * (c - b);
        tol = 2.0 * macheps * b.abs() + t;
        iter += 1;
        if !valid(a) {
            return Err(val("Brent's method a is NAN"));
        }
        if !valid(b) {
            return Err(val("Brent's method b is NAN"));
        }
        if !valid(c) {
            return Err(val("Brent's method c is NAN"));
        }
        if iter > maxiter {
            return Err(sol(format!(
                "Brent's method reached maximum number of steps of {maxiter} "
            )));
        }
        if fb.abs() < 2.0 * macheps * b.abs() {
            return Ok(b);
        }
    }
    Ok(b)
}

/// Halley's method (CoolProp `Halley`, `omega` from the residual options).
pub(crate) fn halley(
    f: &mut dyn Resid1D,
    x0: f64,
    ftol: f64,
    maxiter: i32,
    xtol_rel: f64,
    omega: f64,
) -> Result<f64> {
    let mut iter = 0;
    let mut x = x0;
    let mut fval: f64 = 999.0;
    while iter < 2 || fval.abs() > ftol {
        if f.input_not_in_range(x) {
            return Err(val(format!("Input [{x:.15}] is out of range")));
        }
        fval = f.call(x)?;
        let dfdx = f.deriv(x)?;
        let d2fdx2 = f.second_deriv(x)?;
        if !valid(fval) {
            return Err(val("Residual function in Halley returned invalid number"));
        }
        if !valid(dfdx) {
            return Err(val("Derivative function in Halley returned invalid number"));
        }
        let dx = -omega * (2.0 * fval * dfdx) / (2.0 * pow2(dfdx) - fval * d2fdx2);
        x += dx;
        if (dx / x).abs() < xtol_rel {
            return Ok(x);
        }
        if iter > maxiter {
            return Err(sol("Halley reached maximum number of iterations"));
        }
        iter += 1;
    }
    Ok(x)
}

/// Fourth-order Householder method (CoolProp `Householder4`).
pub(crate) fn householder4(f: &mut dyn Resid1D, x0: f64, ftol: f64, maxiter: i32) -> Result<f64> {
    let xtol_rel = 1e-12;
    let omega = 1.0;
    let mut iter = 1;
    let mut x = x0;
    let mut fval: f64 = 999.0;
    while iter < 2 || fval.abs() > ftol {
        if f.input_not_in_range(x) {
            return Err(val(format!("Input [{x}] is out of range")));
        }
        fval = f.call(x)?;
        let dfdx = f.deriv(x)?;
        let d2fdx2 = f.second_deriv(x)?;
        let d3fdx3 = f.third_deriv(x)?;
        if !valid(fval) {
            return Err(val(
                "Residual function in Householder4 returned invalid number",
            ));
        }
        if !valid(dfdx) {
            return Err(val(
                "Derivative function in Householder4 returned invalid number",
            ));
        }
        if !valid(d2fdx2) {
            return Err(val(
                "Second derivative function in Householder4 returned invalid number",
            ));
        }
        if !valid(d3fdx3) {
            return Err(val(
                "Third derivative function in Householder4 returned invalid number",
            ));
        }
        let dx = -omega * fval * (pow2(dfdx) - fval * d2fdx2 / 2.0)
            / (pow3(dfdx) - fval * dfdx * d2fdx2 + d3fdx3 * pow2(fval) / 6.0);
        x += dx;
        if (dx / x).abs() < xtol_rel {
            return Ok(x);
        }
        if iter > maxiter {
            return Err(sol("Householder4 reached maximum number of iterations"));
        }
        iter += 1;
    }
    Ok(x)
}

/// Secant method (CoolProp `Secant`).
pub(crate) fn secant(f: &mut dyn Resid1D, x0: f64, dx: f64, tol: f64, maxiter: i32) -> Result<f64> {
    let omega = 1.0;
    let (mut x1, mut x2, mut x3, mut y1) = (0.0, 0.0, 0.0, 0.0);
    let mut x;
    let mut fval: f64 = 999.0;
    let mut iter = 1;
    if dx.abs() == 0.0 {
        return Ok(HUGE);
    }
    while iter <= 2 || fval.abs() > tol {
        if iter == 1 {
            x1 = x0;
        }
        if iter == 2 {
            x2 = x0 + dx;
        }
        x = if iter == 1 { x1 } else { x2 };
        if f.input_not_in_range(x) {
            return Err(val(format!("Input [{x}] is out of range")));
        }
        fval = f.call(x)?;
        if !valid(fval) {
            return Err(val("Residual function in secant returned invalid number"));
        }
        if iter == 1 {
            y1 = fval;
        }
        if iter > 1 {
            let deltax = x2 - x1;
            if deltax.abs() < 1e-14 {
                return Ok(x);
            }
            let y2 = fval;
            let deltay = y2 - y1;
            if iter > 2 && deltay.abs() < 1e-14 {
                return Ok(x);
            }
            x3 = x2 - omega * y2 / (y2 - y1) * (x2 - x1);
            y1 = y2;
            x1 = x2;
            x2 = x3;
        }
        if iter > maxiter {
            return Err(sol("Secant reached maximum number of iterations"));
        }
        iter += 1;
    }
    Ok(x3)
}

/// Secant variant that returns its best estimate when the residual becomes
/// invalid (CoolProp `ExtrapolatingSecant`).
pub(crate) fn extrapolating_secant(
    f: &mut dyn Resid1D,
    x0: f64,
    dx: f64,
    tol: f64,
    maxiter: i32,
) -> Result<f64> {
    let omega = 1.0;
    let (mut x1, mut x2, mut x3, mut y0, mut y1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut x;
    let mut fval: f64 = 999.0;
    let mut iter = 1;
    if dx.abs() == 0.0 {
        return Ok(HUGE);
    }
    while iter <= 2 || fval.abs() > tol {
        if iter == 1 {
            x1 = x0;
        }
        if iter == 2 {
            x2 = x0 + dx;
        }
        x = if iter == 1 { x1 } else { x2 };
        if f.input_not_in_range(x) {
            return Err(val(format!("Input [{x}] is out of range")));
        }
        fval = f.call(x)?;
        if !valid(fval) {
            if iter == 1 {
                return Ok(x);
            }
            return Ok(x2 - omega * y1 / (y1 - y0) * (x2 - x1));
        }
        if iter == 1 {
            y1 = fval;
        }
        if iter > 1 {
            let deltax = x2 - x1;
            if deltax.abs() < 1e-14 {
                return Ok(x);
            }
            let y2 = fval;
            let deltay = y2 - y1;
            if iter > 2 && deltay.abs() < 1e-14 {
                return Ok(x);
            }
            x3 = x2 - omega * y2 / (y2 - y1) * (x2 - x1);
            y0 = y1;
            y1 = y2;
            x1 = x2;
            x2 = x3;
        }
        if iter > maxiter {
            return Err(sol("Secant reached maximum number of iterations"));
        }
        iter += 1;
    }
    Ok(x3)
}

// ---------------------------------------------------------------------------
// TOMS 748 (boost::math::tools::toms748_solve with eps_tolerance and the
// default throwing error policy).
// ---------------------------------------------------------------------------

/// `eps_tolerance<double>(bits)`.
pub(crate) fn eps_tolerance(bits: u32) -> f64 {
    let e = 2f64.dpowi(1 - bits.min(i32::MAX as u32) as i32);
    e.max(4.0 * DBL_EPSILON)
}

#[inline]
fn tol_ok(eps: f64, a: f64, b: f64) -> bool {
    (a - b).abs() <= eps * a.abs().min(b.abs())
}

#[inline]
fn sign(x: f64) -> i32 {
    if x > 0.0 {
        1
    } else if x < 0.0 {
        -1
    } else {
        0
    }
}

fn safe_div(num: f64, denom: f64, r: f64) -> f64 {
    if denom.abs() < 1.0 && (denom * f64::MAX).abs() <= num.abs() {
        return r;
    }
    num / denom
}

fn secant_interpolate(a: f64, b: f64, fa: f64, fb: f64) -> f64 {
    let tol = DBL_EPSILON * 5.0;
    let c = a - (fa / (fb - fa)) * (b - a);
    if c <= a + a.abs() * tol || c >= b - b.abs() * tol {
        return (a + b) / 2.0;
    }
    c
}

fn quadratic_interpolate(a: f64, b: f64, d: f64, fa: f64, fb: f64, fd: f64, count: u32) -> f64 {
    let bq = safe_div(fb - fa, b - a, f64::MAX);
    let mut aq = safe_div(fd - fb, d - b, f64::MAX);
    aq = safe_div(aq - bq, d - a, 0.0);
    if aq == 0.0 {
        return secant_interpolate(a, b, fa, fb);
    }
    let mut c = if sign(aq) * sign(fa) > 0 { a } else { b };
    for _ in 1..=count {
        c -= safe_div(
            fa + (bq + aq * (c - b)) * (c - a),
            bq + aq * (2.0 * c - a - b),
            1.0 + c - a,
        );
    }
    if c <= a || c >= b {
        c = secant_interpolate(a, b, fa, fb);
    }
    c
}

#[allow(clippy::too_many_arguments)]
fn cubic_interpolate(a: f64, b: f64, d: f64, e: f64, fa: f64, fb: f64, fd: f64, fe: f64) -> f64 {
    let q11 = (d - e) * fd / (fe - fd);
    let q21 = (b - d) * fb / (fd - fb);
    let q31 = (a - b) * fa / (fb - fa);
    let d21 = (b - d) * fd / (fd - fb);
    let d31 = (a - b) * fb / (fb - fa);
    let q22 = (d21 - q11) * fb / (fe - fb);
    let q32 = (d31 - q21) * fa / (fd - fa);
    let d32 = (d31 - q21) * fd / (fd - fa);
    let q33 = (d32 - q22) * fa / (fe - fa);
    let mut c = q31 + q32 + q33 + a;
    if c <= a || c >= b {
        c = quadratic_interpolate(a, b, d, fa, fb, fd, 3);
    }
    c
}

/// boost `detail::bracket`.  Returns Ok(false) when f(c) is NaN.
#[allow(clippy::too_many_arguments)]
fn bracket(
    f: &mut dyn FnMut(f64) -> Result<f64>,
    a: &mut f64,
    b: &mut f64,
    mut c: f64,
    fa: &mut f64,
    fb: &mut f64,
    d: &mut f64,
    fd: &mut f64,
) -> Result<bool> {
    let tol = DBL_EPSILON * 2.0;
    if (*b - *a) < 2.0 * tol * *a {
        c = *a + (*b - *a) / 2.0;
    } else if c <= *a + a.abs() * tol {
        c = *a + a.abs() * tol;
    } else if c >= *b - b.abs() * tol {
        c = *b - b.abs() * tol;
    }
    let fc = f(c)?;
    if fc.is_nan() {
        *d = c;
        return Ok(false);
    }
    if fc == 0.0 {
        *a = c;
        *fa = 0.0;
        *d = 0.0;
        *fd = 0.0;
        return Ok(true);
    }
    if sign(*fa) * sign(fc) < 0 {
        *d = *b;
        *fd = *fb;
        *b = c;
        *fb = fc;
    } else {
        *d = *a;
        *fd = *fa;
        *a = c;
        *fa = fc;
    }
    Ok(true)
}

/// boost `toms748_solve(f, ax, bx, fax, fbx, tol, max_iter)`; returns the
/// final bracket.  Domain errors (bad bracket, NaN) become `HeosError::Value`.
pub(crate) fn toms748(
    f: &mut dyn FnMut(f64) -> Result<f64>,
    ax: f64,
    bx: f64,
    fax: f64,
    fbx: f64,
    eps: f64,
    max_iter: u64,
) -> Result<(f64, f64)> {
    const FUNC: &str = "boost::math::tools::toms748_solve<double>";
    if max_iter == 0 {
        return Ok((ax, bx));
    }
    let mut count = max_iter;
    let (mut a, mut b) = (ax, bx);
    if a >= b {
        return Err(val(format!(
            "Error in function {FUNC}: Parameters a and b out of order: a={a}"
        )));
    }
    let (mut fa, mut fb) = (fax, fbx);
    if tol_ok(eps, a, b) || fa == 0.0 || fb == 0.0 {
        if fa == 0.0 {
            b = a;
        } else if fb == 0.0 {
            a = b;
        }
        return Ok((a, b));
    }
    if fa.is_nan() || fb.is_nan() {
        return Err(val(format!(
            "Error in function {FUNC}: The function returned NaN at an end point of the interval, so the root can not be located"
        )));
    }
    if sign(fa) * sign(fb) > 0 {
        return Err(val(format!(
            "Error in function {FUNC}: Parameters a and b do not bracket the root: a={a}"
        )));
    }
    let nan_exit = |x: f64| {
        val(format!(
            "Error in function {FUNC}: The function returned NaN at {x}, so the root can not be located"
        ))
    };
    let mut fe = 1e5;
    let mut e = 1e5;
    let mut fd = 1e5;
    let mut d = 0.0;
    let mu = 0.5;
    if fa != 0.0 {
        let c = secant_interpolate(a, b, fa, fb);
        if !bracket(f, &mut a, &mut b, c, &mut fa, &mut fb, &mut d, &mut fd)? {
            return Err(nan_exit(d));
        }
        count -= 1;
        if count != 0 && fa != 0.0 && !tol_ok(eps, a, b) {
            let c = quadratic_interpolate(a, b, d, fa, fb, fd, 2);
            e = d;
            fe = fd;
            if !bracket(f, &mut a, &mut b, c, &mut fa, &mut fb, &mut d, &mut fd)? {
                return Err(nan_exit(d));
            }
            count -= 1;
        }
    }
    while count != 0 && fa != 0.0 && !tol_ok(eps, a, b) {
        let a0 = a;
        let b0 = b;
        let min_diff = f64::MIN_POSITIVE * 32.0;
        let prof = |fa: f64, fb: f64, fd: f64, fe: f64| {
            (fa - fb).abs() < min_diff
                || (fa - fd).abs() < min_diff
                || (fa - fe).abs() < min_diff
                || (fb - fd).abs() < min_diff
                || (fb - fe).abs() < min_diff
                || (fd - fe).abs() < min_diff
        };
        let c = if prof(fa, fb, fd, fe) {
            quadratic_interpolate(a, b, d, fa, fb, fd, 2)
        } else {
            cubic_interpolate(a, b, d, e, fa, fb, fd, fe)
        };
        e = d;
        fe = fd;
        if !bracket(f, &mut a, &mut b, c, &mut fa, &mut fb, &mut d, &mut fd)? {
            return Err(nan_exit(d));
        }
        count -= 1;
        if count == 0 || fa == 0.0 || tol_ok(eps, a, b) {
            break;
        }
        let c = if prof(fa, fb, fd, fe) {
            quadratic_interpolate(a, b, d, fa, fb, fd, 3)
        } else {
            cubic_interpolate(a, b, d, e, fa, fb, fd, fe)
        };
        if !bracket(f, &mut a, &mut b, c, &mut fa, &mut fb, &mut d, &mut fd)? {
            return Err(nan_exit(d));
        }
        count -= 1;
        if count == 0 || fa == 0.0 || tol_ok(eps, a, b) {
            break;
        }
        let (u, fu) = if fa.abs() < fb.abs() {
            (a, fa)
        } else {
            (b, fb)
        };
        let mut c = u - 2.0 * (fu / (fb - fa)) * (b - a);
        if (c - u).abs() > (b - a) / 2.0 {
            c = a + (b - a) / 2.0;
        }
        e = d;
        fe = fd;
        if !bracket(f, &mut a, &mut b, c, &mut fa, &mut fb, &mut d, &mut fd)? {
            return Err(nan_exit(d));
        }
        count -= 1;
        if count == 0 || fa == 0.0 || tol_ok(eps, a, b) {
            break;
        }
        if (b - a) < mu * (b0 - a0) {
            continue;
        }
        e = d;
        fe = fd;
        let mid = a + (b - a) / 2.0;
        if !bracket(f, &mut a, &mut b, mid, &mut fa, &mut fb, &mut d, &mut fd)? {
            return Err(nan_exit(d));
        }
        count -= 1;
    }
    if fa == 0.0 {
        b = a;
    } else if fb == 0.0 {
        a = b;
    }
    Ok((a, b))
}

/// Solve `j · x = r` for a 2x2 system the way Eigen's
/// `ColPivHouseholderQR::solve` does (Eigen 3.4 algorithm, specialised to two
/// columns), as CoolProp uses it in `NDNewtonRaphson_Jacobian` and the ECS
/// conformal-state solver.  The rank decision matters: for a numerically
/// rank-deficient Jacobian (e.g. the conformal solver at near-ideal-gas
/// states, where both residual rows are proportional) Eigen drops the
/// second pivot and sets that unknown's step to zero instead of taking a
/// huge step along the null space.
pub(crate) fn colpiv_qr_solve2(j: [[f64; 2]; 2], r: [f64; 2]) -> [f64; 2] {
    const EPS: f64 = f64::EPSILON;
    let rows = 2.0;
    let mut qr = j;
    let mut norms_direct = [
        (qr[0][0] * qr[0][0] + qr[1][0] * qr[1][0]).sqrt(),
        (qr[0][1] * qr[0][1] + qr[1][1] * qr[1][1]).sqrt(),
    ];
    let mut norms_updated = norms_direct;
    let maxn = if norms_updated[1] > norms_updated[0] {
        norms_updated[1]
    } else {
        norms_updated[0]
    };
    let threshold_helper = (maxn * EPS) * (maxn * EPS) / rows;
    let norm_downdate_threshold = EPS.sqrt();
    let mut nonzero_pivots = 2usize;
    let mut perm = [0usize, 1usize];
    let mut h_coeffs = [0.0f64; 2];

    // k = 0
    let biggest = if norms_updated[1] > norms_updated[0] {
        1
    } else {
        0
    };
    if norms_updated[biggest] * norms_updated[biggest] < threshold_helper * rows {
        nonzero_pivots = 0;
    }
    if biggest != 0 {
        for row in qr.iter_mut() {
            row.swap(0, 1);
        }
        norms_updated.swap(0, 1);
        norms_direct.swap(0, 1);
        perm.swap(0, 1);
    }
    let essential0 = {
        let c0 = qr[0][0];
        let tail_sq = qr[1][0] * qr[1][0];
        let (tau, beta, ess) = if tail_sq <= f64::MIN_POSITIVE {
            (0.0, c0, 0.0)
        } else {
            let mut beta = (c0 * c0 + tail_sq).sqrt();
            if c0 >= 0.0 {
                beta = -beta;
            }
            ((beta - c0) / beta, beta, qr[1][0] / (c0 - beta))
        };
        h_coeffs[0] = tau;
        qr[0][0] = beta;
        qr[1][0] = ess;
        if tau != 0.0 {
            let tmp = ess * qr[1][1] + qr[0][1];
            qr[0][1] -= tau * tmp;
            qr[1][1] -= tau * ess * tmp;
        }
        if norms_updated[1] != 0.0 {
            let mut temp = qr[0][1].abs() / norms_updated[1];
            temp = (1.0 + temp) * (1.0 - temp);
            if temp < 0.0 {
                temp = 0.0;
            }
            let ratio = norms_updated[1] / norms_direct[1];
            let temp2 = temp * (ratio * ratio);
            if temp2 <= norm_downdate_threshold {
                norms_direct[1] = qr[1][1].abs();
                norms_updated[1] = norms_direct[1];
            } else {
                norms_updated[1] *= temp.sqrt();
            }
        }
        ess
    };
    // k = 1 (one remaining row: the Householder reflection is the identity)
    if nonzero_pivots == 2 && norms_updated[1] * norms_updated[1] < threshold_helper * (rows - 1.0)
    {
        nonzero_pivots = 1;
    }
    h_coeffs[1] = 0.0;

    if nonzero_pivots == 0 {
        return [0.0, 0.0];
    }
    // c = Qᵀ r (only the first reflection is non-trivial)
    let mut c = r;
    if h_coeffs[0] != 0.0 {
        let tmp = essential0 * c[1] + c[0];
        c[0] -= h_coeffs[0] * tmp;
        c[1] -= h_coeffs[0] * essential0 * tmp;
    }
    let mut x = [0.0f64; 2];
    if nonzero_pivots == 2 {
        let x1 = c[1] / qr[1][1];
        let x0 = (c[0] - qr[0][1] * x1) / qr[0][0];
        x[perm[0]] = x0;
        x[perm[1]] = x1;
    } else {
        x[perm[0]] = c[0] / qr[0][0];
        x[perm[1]] = 0.0;
    }
    x
}

/// Solve a 2x2 linear system with CoolProp's Gauss-Jordan elimination with
/// partial pivoting (`linsolve_Gauss_Jordan`).
pub(crate) fn linsolve2(j: [[f64; 2]; 2], r: [f64; 2]) -> Result<[f64; 2]> {
    let mut ab = [[j[0][0], j[0][1], r[0]], [j[1][0], j[1][1], r[1]]];
    let n = 2;
    for col in 0..n {
        let mut index = col;
        let mut max = 0.0;
        for (row, abrow) in ab.iter().enumerate().skip(col) {
            let v = abrow[col];
            if v.abs() > max {
                max = v.abs();
                index = row;
            }
        }
        if ab[index][col].abs() < 10.0 * DBL_EPSILON {
            return Err(val(format!(
                "Zero occurred in row {index}, the matrix is singular. "
            )));
        }
        ab.swap(col, index);
        let pivot = ab[col][col];
        for c in 0..3 {
            ab[col][c] /= pivot;
        }
        if col < n - 1 {
            for row in col + 1..n {
                let mult = ab[row][col];
                for c in 0..3 {
                    ab[row][c] -= mult * ab[col][c];
                }
            }
        }
    }
    let col = 1;
    let row = 0;
    let mult = ab[row][col];
    for c in 0..3 {
        ab[row][c] -= mult * ab[col][c];
    }
    Ok([ab[0][2], ab[1][2]])
}
