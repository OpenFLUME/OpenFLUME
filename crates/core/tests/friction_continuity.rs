//! Port of `frictionContinuity.test.ts`: Darcy friction factor continuity and
//! correctness (f vs Reynolds number), regression guard for the C0
//! discontinuity of the old laminar→turbulent blend.
//!
//! The fixed correlation:
//!   Re < 2300         → f = 64/Re (Hagen–Poiseuille, exact)
//!   Re ≥ 4000         → Swamee–Jain (Colebrook approximation)
//!   2300 ≤ Re < 4000  → smoothstep blend of 64/Re and Swamee–Jain, both
//!                       evaluated at the actual Re (zero endpoint slope ⇒ C0 and C1).

use openflume_core::components::{Bend, BranchComponent, DropContext, Pipe};
use openflume_core::dual::{Dual, variable};
use openflume_core::math::DetMath;

const RE_LAM: f64 = 2300.0;
const RE_TURB: f64 = 4000.0;
const RHO: f64 = 998.0;
const MU: f64 = 1e-3;
const CTX: DropContext<'static> = DropContext {
    t: None,
    temperature: None,
    fluid: None,
    p_from: None,
    p_to: None,
};

fn pd(c: &dyn BranchComponent, mdot: f64) -> f64 {
    c.pressure_drop(mdot, RHO, MU, &CTX).unwrap()
}

/// Darcy friction factor implicit in `Pipe::pressure_drop`.
fn pipe_f(pipe: &Pipe, re: f64) -> f64 {
    let d = pipe.diameter;
    let a = pipe.area;
    let v = (re * MU) / (RHO * d);
    let mdot = RHO * a * v;
    let dp = pd(pipe, mdot);
    (dp * 2.0 * d) / (pipe.length * RHO * v * v)
}

fn bend_f(bend: &Bend, re: f64) -> f64 {
    bend.friction_factor(re)
}

/// Swamee–Jain explicit approximation (the correlation's turbulent branch).
fn swamee_jain(re: f64, eps_over_d: f64) -> f64 {
    let rhs = eps_over_d / 3.7 + 5.74 / re.dpowf(0.9);
    0.25 / rhs.dlog10().dpowi(2)
}

/// Iterative solution of the implicit Colebrook equation (reference truth).
fn colebrook(re: f64, eps_over_d: f64) -> f64 {
    let mut f = 0.02_f64;
    for _ in 0..200 {
        let inv = -2.0 * (eps_over_d / 3.7 + 2.51 / (re * f.sqrt())).dlog10();
        f = 1.0 / (inv * inv);
    }
    f
}

/// Upper bound on |df/dRe| at the left point of a sample interval.
///  - Laminar: |df/dRe| = 64/Re², and since 64/Re is convex the secant slope
///    over an interval is bounded by the tangent at its left end.
///  - Transition/turbulent: measured worst |df/dRe| ≈ 1.3e-5 (in the blend
///    just above Re = 2300); a 2.5e-5 bound gives ~2× margin while still
///    catching the old 2.4e-3 jump secant.
fn slope_bound(re_left: f64) -> f64 {
    (64.0 / (re_left * re_left)).max(2.5e-5)
}

/// 500 log-spaced 100→1e7 plus a dense linear sweep (2000 points) across
/// 1500→5000 covering the whole transition.
fn re_grid() -> Vec<f64> {
    let mut grid = Vec::new();
    let n_log = 500;
    let (log_min, log_max) = (100f64.dlog10(), 1e7f64.dlog10());
    for i in 0..n_log {
        grid.push(10f64.dpowf(log_min + ((log_max - log_min) * i as f64) / (n_log - 1) as f64));
    }
    let n_lin = 2000;
    for i in 0..=n_lin {
        grid.push(1500.0 + (3500.0 * i as f64) / n_lin as f64);
    }
    grid.sort_by(|a, b| a.partial_cmp(b).unwrap());
    grid
}

fn mdot_at(re: f64, d: f64, a: f64) -> f64 {
    RHO * a * ((re * MU) / (RHO * d))
}

mod pipe {
    use super::*;

    fn pipe() -> Pipe {
        Pipe::new(10.0, 0.05, 1e-5)
    }

    #[test]
    fn c0_no_jump_between_adjacent_samples_over_100_to_1e7() {
        let pipe = pipe();
        let grid = re_grid();
        let mut prev_f = pipe_f(&pipe, grid[0]);
        let mut prev_re = grid[0];
        for &re in &grid[1..] {
            let f = pipe_f(&pipe, re);
            let allowed = slope_bound(prev_re) * (re - prev_re) + 1e-9;
            let jump = (f - prev_f).abs();
            assert!(
                jump <= allowed,
                "f jump {jump} at Re={prev_re:.1}→{re:.1} exceeds continuity bound {allowed}"
            );
            prev_f = f;
            prev_re = re;
        }
    }

    #[test]
    fn c1_one_sided_derivatives_agree_at_both_transition_edges() {
        let pipe = pipe();
        for e in [RE_LAM, RE_TURB] {
            let h = e * 1e-6;
            let d_left = (pipe_f(&pipe, e) - pipe_f(&pipe, e - h)) / h;
            let d_right = (pipe_f(&pipe, e + h) - pipe_f(&pipe, e)) / h;
            let scale = d_left.abs().max(d_right.abs());
            assert!(
                (d_left - d_right).abs() <= 1e-10 + 0.01 * scale,
                "derivative kink at Re={e}: left={d_left}, right={d_right}"
            );
            // Documented "no pathological derivative" bound for the whole domain
            assert!(scale < 2.5e-5);
        }
    }

    #[test]
    fn laminar_branch_matches_64_over_re_exactly() {
        let pipe = pipe();
        for re in [50.0, 100.0, 500.0, 1000.0, 2000.0, 2299.0] {
            let f = pipe_f(&pipe, re);
            let exact = 64.0 / re;
            assert!(((f - exact) / exact).abs() < 1e-9, "Re={re}");
        }
        // Exactly at the laminar cutoff the value must be 64/Re (not 64/2300 frozen)
        let f_edge = pipe_f(&pipe, RE_LAM);
        assert!(((f_edge - 64.0 / RE_LAM) / (64.0 / RE_LAM)).abs() < 1e-9);
    }

    #[test]
    fn turbulent_branch_matches_colebrook_within_3_percent() {
        for (rough_d, eps_over_d) in [(0.0, 0.0), (5e-6, 1e-4), (5e-5, 1e-3)] {
            let p = Pipe::new(10.0, 0.05, rough_d);
            for re in [4000.0, 1e4, 1e5, 1e6, 1e7] {
                let f = pipe_f(&p, re);
                let f_c = colebrook(re, eps_over_d);
                assert!(
                    ((f - f_c) / f_c).abs() < 0.03,
                    "Re={re}, ε/D={eps_over_d}: f={f} vs Colebrook {f_c}"
                );
            }
        }
    }

    #[test]
    fn dual_derivative_matches_central_fd_through_the_transition() {
        let pipe = pipe();
        for re in [1800.0, 2290.0, 2600.0, 3300.0, 3990.0, 4100.0, 1e4] {
            let mdot = mdot_at(re, pipe.diameter, pipe.area);
            let h = mdot * 1e-6;
            let fd = (pd(&pipe, mdot + h) - pd(&pipe, mdot - h)) / (2.0 * h);
            let dual: Dual = pipe
                .pressure_drop_dual(variable(mdot), Dual::from(RHO), Dual::from(MU), &CTX)
                .unwrap();
            // Primal must agree with the scalar path too
            assert!((dual.v - pd(&pipe, mdot)).abs() < 1e-9);
            let rel_err = (dual.d - fd).abs() / fd.abs().max(1e-12);
            assert!(rel_err < 1e-6, "Re={re}: dual.d={} vs FD={fd}", dual.d);
        }
    }
}

mod bend {
    use super::*;

    fn bend() -> Bend {
        Bend::new(0.05, 90.0, 2.0, 1e-5)
    }

    #[test]
    fn c0_no_jump_between_adjacent_samples_over_100_to_1e7() {
        let bend = bend();
        let grid = re_grid();
        let mut prev_f = bend_f(&bend, grid[0]);
        let mut prev_re = grid[0];
        for &re in &grid[1..] {
            let f = bend_f(&bend, re);
            let allowed = slope_bound(prev_re) * (re - prev_re) + 1e-9;
            assert!(
                (f - prev_f).abs() <= allowed,
                "f jump at Re={prev_re:.1}→{re:.1}"
            );
            prev_f = f;
            prev_re = re;
        }
    }

    #[test]
    fn matches_the_pipe_correlation_exactly_shared_implementation() {
        let bend = bend();
        let pipe = Pipe::new(10.0, 0.05, 1e-5);
        for re in [
            100.0, 1000.0, 2000.0, 2300.0, 2600.0, 3300.0, 4000.0, 1e5, 1e7,
        ] {
            assert!((bend_f(&bend, re) - pipe_f(&pipe, re)).abs() < 1e-12);
        }
    }

    #[test]
    fn laminar_limit_is_64_over_re_and_blend_edges_match_branch_values() {
        let bend = bend();
        assert!(((bend_f(&bend, 2299.0) - 64.0 / 2299.0) / (64.0 / 2299.0)).abs() < 1e-9);
        // Just above the lower edge, the blend must START at 64/Re, not 64/2300
        let f_edge = bend_f(&bend, RE_LAM + 1e-6);
        assert!(((f_edge - 64.0 / RE_LAM) / (64.0 / RE_LAM)).abs() < 1e-6);
        // Upper edge matches Swamee–Jain at Re = 4000
        let f_top = bend_f(&bend, RE_TURB);
        assert!((f_top - swamee_jain(RE_TURB, 1e-5 / 0.05)).abs() < 1e-12);
    }

    #[test]
    fn dual_derivative_matches_central_fd_through_the_transition() {
        let bend = bend();
        for re in [1800.0, 2290.0, 2600.0, 3300.0, 3990.0, 4100.0, 1e4] {
            let a = bend.area().unwrap();
            let mdot = mdot_at(re, bend.diameter, a);
            let h = mdot * 1e-6;
            let fd = (pd(&bend, mdot + h) - pd(&bend, mdot - h)) / (2.0 * h);
            let dual = bend
                .pressure_drop_dual(variable(mdot), Dual::from(RHO), Dual::from(MU), &CTX)
                .unwrap();
            assert!((dual.v - pd(&bend, mdot)).abs() < 1e-9);
            let rel_err = (dual.d - fd).abs() / fd.abs().max(1e-12);
            assert!(rel_err < 1e-6, "Re={re}: dual.d={} vs FD={fd}", dual.d);
        }
    }
}

/// Non-finite Reynolds numbers (zero-viscosity fluids) take the fully-rough
/// limit on both the scalar and the dual path.
#[test]
fn zero_viscosity_gives_a_finite_fully_rough_friction_on_both_paths() {
    let pipe = Pipe::new(10.0, 0.05, 1e-5);
    let s = pipe.pressure_drop(0.5, RHO, 0.0, &CTX).unwrap();
    let d = pipe
        .pressure_drop_dual(variable(0.5), Dual::from(RHO), Dual::from(0.0), &CTX)
        .unwrap();
    assert!(s.is_finite() && d.v.is_finite() && d.d.is_finite());
    assert!((s - d.v).abs() <= 1e-12 * s.abs());
}
