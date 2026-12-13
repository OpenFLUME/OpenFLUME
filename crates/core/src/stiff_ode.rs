//! Small, self-contained stiff ODE integrator for node-local chemistry.
//!
//! Uses BDF1 (backward Euler, 1st-order) with adaptive sub-stepping and a
//! dense Newton solve per sub-step. The system is only Ns×Ns per node — tiny.
//!
//! NOTE: BDF1 is weaker than a Rosenbrock or BDF2+ method. 1st-order accuracy
//! means many small sub-steps are needed for tight tolerances, which matters
//! for future real-chemistry networks. Upgrading the integrator is a known
//! future improvement path.
//!
//! Algorithm:
//! ```text
//!   G(y) = y - yprev - dt·f(t, y) = 0
//!   J_G  = I - dt·J_f
//!   Newton: y_{k+1} = y_k - J_G^{-1}·G(y_k)
//! ```
//!
//! Step-doubling error estimate:
//! ```text
//!   y1  = one step of size dt
//!   y2  = two steps of size dt/2
//!   err = |y2 - y1| / (atol + rtol·|y2|)
//!   accept if err ≤ 1, shrink dt and retry otherwise.
//! ```
//!
//! All `Math.max`/`Math.min` of the TS are [`js_max`]/[`js_min`], so a NaN in
//! the state or the derivative poisons the error estimate exactly as in JS.

use crate::js_compat::{js_max, js_min, js_number_to_string};

/// Pivot below which the dense solve regularises. Unlike
/// `solver::linalg::solve_dense` this private copy replaces a tiny pivot by
/// `+1e-14` regardless of sign (as the TS `stiffOde.ts` always did); it is
/// kept separate because the two behaviours are both pinned by results.
const PIVOT_FLOOR: f64 = 1e-14;

fn solve_dense(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = a
        .iter()
        .zip(b)
        .map(|(row, bi)| {
            let mut r = row.clone();
            r.push(*bi);
            r
        })
        .collect();

    for i in 0..n {
        let mut max_row = i;
        let mut max_val = m[i][i].abs();
        for k in (i + 1)..n {
            let v = m[k][i].abs();
            if v > max_val {
                max_val = v;
                max_row = k;
            }
        }
        if max_val < PIVOT_FLOOR {
            m[i][i] = PIVOT_FLOOR;
        } else {
            m.swap(i, max_row);
        }

        for k in (i + 1)..n {
            let factor = m[k][i] / m[i][i];
            for j in i..=n {
                let t = factor * m[i][j];
                m[k][j] -= t;
            }
        }
    }

    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = m[i][n];
        for j in (i + 1)..n {
            sum -= m[i][j] * x[j];
        }
        x[i] = sum / m[i][i];
    }
    x
}

/// Dense forward-difference Jacobian of `f` at `(t, y)`.
fn fd_jacobian<F>(f: &mut F, t: f64, y: &[f64], f_val: &[f64]) -> Vec<Vec<f64>>
where
    F: FnMut(f64, &[f64]) -> Vec<f64>,
{
    let n = y.len();
    let mut j = vec![vec![0.0; n]; n];
    for k in 0..n {
        let h = js_max(1e-8, y[k].abs() * 1e-6);
        let mut y_pert = y.to_vec();
        y_pert[k] += h;
        let f_pert = f(t, &y_pert);
        for i in 0..n {
            j[i][k] = (f_pert[i] - f_val[i]) / h;
        }
    }
    j
}

/// Options for [`integrate_bdf1`]; `None` selects the default.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bdf1Options {
    /// Absolute tolerance (default 1e-8).
    pub atol: Option<f64>,
    /// Relative tolerance (default 1e-6).
    pub rtol: Option<f64>,
    /// Smallest step (default 1e-12).
    pub dt_min: Option<f64>,
    /// Largest step (default `tf - t0`).
    pub dt_max: Option<f64>,
    /// Cap on counted steps (default 10000).
    pub max_steps: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bdf1Result {
    pub y: Vec<f64>,
    pub n_steps: u32,
    pub n_rejected: u32,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum StiffOdeError {
    #[error("BDF1 exceeded maxSteps ({max_steps}) at t={} dt={}", js_number_to_string(*.t), js_number_to_string(*.dt))]
    MaxSteps { max_steps: u32, t: f64, dt: f64 },
    /// The step size or error estimate became NaN (non-finite derivative).
    /// The TS version loops forever in this case; here it is an error.
    #[error("BDF1 step size became non-finite at t={}", js_number_to_string(*.t))]
    NonFinite { t: f64 },
}

/// Integrate dy/dt = f(t, y) from `t0` to `tf` with BDF1 + adaptive stepping.
pub fn integrate_bdf1<F>(
    mut f: F,
    y0: &[f64],
    t0: f64,
    tf: f64,
    options: Bdf1Options,
) -> Result<Bdf1Result, StiffOdeError>
where
    F: FnMut(f64, &[f64]) -> Vec<f64>,
{
    let atol = options.atol.unwrap_or(1e-8);
    let rtol = options.rtol.unwrap_or(1e-6);
    let dt_min = options.dt_min.unwrap_or(1e-12);
    let dt_max = options.dt_max.unwrap_or(tf - t0);
    let max_steps = options.max_steps.unwrap_or(10000);

    let mut y = y0.to_vec();
    let mut t = t0;
    let mut dt = js_min(dt_max, js_max(dt_min, tf - t0));
    let mut n_steps: u32 = 0;
    let mut n_rejected: u32 = 0;

    let n = y0.len();

    while t < tf {
        if n_steps >= max_steps {
            return Err(StiffOdeError::MaxSteps { max_steps, t, dt });
        }
        dt = js_min(dt, tf - t);
        if dt.is_nan() {
            return Err(StiffOdeError::NonFinite { t });
        }

        // One full step of size dt
        let y1 = bdf1_step(&mut f, t, &y, dt, n, atol);

        // Two steps of size dt/2
        let y_mid = bdf1_step(&mut f, t, &y, dt / 2.0, n, atol);
        let y2 = bdf1_step(&mut f, t + dt / 2.0, &y_mid, dt / 2.0, n, atol);

        // Error estimate
        let mut err = 0.0;
        for i in 0..n {
            let scale = atol + rtol * js_max(y1[i].abs(), y2[i].abs());
            err = js_max(err, (y2[i] - y1[i]).abs() / scale);
        }

        if err <= 1.0 {
            // Accept y2 (more accurate)
            y = y2;
            t += dt;
            n_steps += 2;
            // Grow step slightly
            let dt_new = dt * js_min(5.0, js_max(0.2, 0.9 * (1.0 / js_max(err, 1e-10)).sqrt()));
            dt = js_min(dt_max, js_max(dt_min, dt_new));
        } else {
            n_rejected += 1;
            let dt_new = dt * js_min(0.5, js_max(0.1, 0.9 * (1.0 / err).sqrt()));
            if dt_new < dt_min {
                // Accept at minimum step to avoid infinite loop
                y = y2;
                t += dt;
                n_steps += 2;
                dt = dt_min;
            } else {
                dt = js_max(dt_min, dt_new);
                continue;
            }
        }
    }

    Ok(Bdf1Result {
        y,
        n_steps,
        n_rejected,
    })
}

/// Single BDF1 step: solve `y - yPrev - dt·f(t+dt, y) = 0` via Newton.
fn bdf1_step<F>(f: &mut F, t: f64, y_prev: &[f64], dt: f64, n: usize, tol: f64) -> Vec<f64>
where
    F: FnMut(f64, &[f64]) -> Vec<f64>,
{
    let mut y = y_prev.to_vec();
    let t_new = t + dt;

    for _iter in 0..20 {
        let f_val = f(t_new, &y);
        let mut g = vec![0.0; n];
        for i in 0..n {
            g[i] = y[i] - y_prev[i] - dt * f_val[i];
        }

        let jf = fd_jacobian(f, t_new, &y, &f_val);
        let jg: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| (if i == j { 1.0 } else { 0.0 }) - dt * jf[i][j])
                    .collect()
            })
            .collect();

        let dy = solve_dense(&jg, &g);
        let mut max_dy = 0.0;
        for i in 0..n {
            y[i] -= dy[i];
            max_dy = js_max(max_dy, dy[i].abs() / js_max(1.0, y[i].abs()));
        }

        if max_dy < tol {
            break;
        }
    }

    y
}
