//! Port of `components.test.ts` and `components2.test.ts`.
//!
//! The TypeScript cases build one- or two-branch networks between boundary
//! nodes and call `solveSteady`.  For a single branch (or a pump + resistance
//! loop) the steady solution is the root of the branch momentum balance, so
//! the component-level cases below solve that balance by bisection on the
//! component's own `pressure_drop` — same physics, same tolerances, no solver
//! needed.  The cases that genuinely need the network solver (energy
//! equation, regulator residual, transient schedules, momentumFlux flags) are
//! run through `solve_steady` / `solve_transient` in the `network` module.

use openflume_core::components::heated_pipe::miropolskii_pipe_h_stub;
use openflume_core::components::{
    AreaChange, Bend, BranchComponent, CheckValve, DropContext, DynamicCheckValve, FlowResistance,
    HeatedPipe, Orifice, Pump, ReliefValve, Valve, critical_pressure_ratio, expansibility_y,
};
use openflume_core::config::decode_network_config;
use openflume_core::fluids::IdealGas;
use openflume_core::math;
use openflume_core::math::DetMath;

const RHO: f64 = 998.0; // water preset in the TS network cases
const MU: f64 = 1e-3;

fn ctx() -> DropContext<'static> {
    DropContext::default()
}

fn dp(c: &dyn BranchComponent, mdot: f64, rho: f64, mu: f64) -> f64 {
    c.pressure_drop(mdot, rho, mu, &ctx()).unwrap()
}

/// Root of a monotone-increasing `f` on `[lo, hi]` by bisection.
fn bisect(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f(mid) > 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Steady flow through one branch between boundaries at `p_from`/`p_to`:
/// the root of `ΔP_component(ṁ) = p_from − p_to`.
fn steady_mdot(c: &dyn BranchComponent, p_from: f64, p_to: f64) -> f64 {
    let ctx = DropContext {
        p_from: Some(p_from),
        p_to: Some(p_to),
        ..DropContext::default()
    };
    bisect(-100.0, 100.0, |m| {
        c.pressure_drop(m, RHO, MU, &ctx).unwrap() - (p_from - p_to)
    })
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

mod pump_operating_point {
    use super::*;

    #[test]
    fn matches_analytical_intersection_within_0_5_percent() {
        let (rho, a, k) = (998.0, 0.01, 80.0);
        let curve = vec![
            [0.0, 50000.0],
            [0.01, 40000.0],
            [0.02, 20000.0],
            [0.03, 0.0],
        ];
        let res_dp = |q: f64| (k * rho * q * q.abs()) / (2.0 * a * a);
        let pump_rise = |q: f64| {
            let c = &curve;
            if q <= c[0][0] {
                let slope = (c[1][1] - c[0][1]) / (c[1][0] - c[0][0]);
                return c[0][1] + slope * (q - c[0][0]);
            }
            if q >= c[3][0] {
                let slope = (c[3][1] - c[2][1]) / (c[3][0] - c[2][0]);
                return c[3][1] + slope * (q - c[3][0]);
            }
            for i in 0..3 {
                if q >= c[i][0] && q <= c[i + 1][0] {
                    let frac = (q - c[i][0]) / (c[i + 1][0] - c[i][0]);
                    return c[i][1] + frac * (c[i + 1][1] - c[i][1]);
                }
            }
            c[3][1]
        };
        // Bisection on difference
        let (mut q_lo, mut q_hi) = (1e-6, 0.03);
        let mut q_mid = 0.0;
        for _ in 0..60 {
            q_mid = (q_lo + q_hi) / 2.0;
            if pump_rise(q_mid) - res_dp(q_mid) > 0.0 {
                q_lo = q_mid;
            } else {
                q_hi = q_mid;
            }
        }
        let expected_mdot = q_mid * rho;

        // Loop A →(pump)→ M →(resistance)→ A: the same ṁ crosses both and the
        // pressure changes sum to zero.
        let pump = Pump::new(curve.clone());
        let res = FlowResistance::new(k, a);
        let mdot = bisect(1e-6, 100.0, |m| {
            dp(&pump, m, rho, MU) + dp(&res, m, rho, MU)
        });
        assert!(
            rel(mdot, expected_mdot) < 0.005,
            "{mdot} vs {expected_mdot}"
        );
    }
}

mod check_valve {
    use super::*;

    const A: f64 = 0.001;
    const CD: f64 = 0.6;
    const DELTA_P: f64 = 10000.0;

    #[test]
    fn forward_flow_matches_orifice_within_1_percent() {
        let expected = CD * A * (2.0 * RHO * DELTA_P).sqrt();
        let cv = CheckValve::new(A, CD);
        let mdot = steady_mdot(&cv, 200000.0, 200000.0 - DELTA_P);
        assert!(rel(mdot, expected) < 0.01);
    }

    #[test]
    fn reverse_flow_leakage_below_1e_6_of_forward_flow_at_same_dp() {
        let expected_forward = CD * A * (2.0 * RHO * DELTA_P).sqrt();
        let cv = CheckValve::new(A, CD);
        let mdot = steady_mdot(&cv, 200000.0 - DELTA_P, 200000.0);
        assert!(mdot.abs() / expected_forward < 1e-6);
    }
}

mod dynamic_check_valve_steady {
    use super::*;

    fn valve(initial_position: f64) -> DynamicCheckValve {
        DynamicCheckValve::new(
            0.001,
            0.6,
            0.05,
            5000.0,
            50.0,
            5.0,
            0.005,
            None,
            initial_position,
        )
    }

    #[test]
    fn holds_the_fixed_initial_position_and_matches_the_orifice_equation() {
        let (a, cd, pos, delta_p) = (0.001, 0.6, 0.4, 10000.0);
        let eff_area = cd * a * pos;
        let expected = eff_area * (2.0 * RHO * delta_p).sqrt();
        // Steady solves never call advance_state — position stays at initialPosition.
        let mdot = steady_mdot(&valve(pos), 200000.0, 200000.0 - delta_p);
        assert!(rel(mdot, expected) < 0.01);
    }

    #[test]
    fn a_closed_valve_blocks_flow_like_the_floor_area() {
        let mdot = steady_mdot(&valve(0.0), 200000.0, 150000.0);
        // Fully-shut floor area (1e-9 m²) throttles flow to a tiny fraction of
        // a 0.001 m² orifice at the same ΔP.
        let open = 0.6 * 0.001 * (2.0 * 998.0 * 50000.0_f64).sqrt();
        assert!(mdot.abs() / open < 1e-3);
    }
}

mod valve_position_sweep {
    use super::*;

    #[test]
    fn mdot_scales_with_position_for_fixed_dp() {
        let run =
            |pos: f64| steady_mdot(&Valve::new(0.001, 0.6, pos, None), 200000.0, 190000.0).abs();
        let (m1, m05, m02, m0) = (run(1.0), run(0.5), run(0.2), run(0.0));
        assert!((m05 - 0.5 * m1).abs() / (0.5 * m1) < 0.01);
        assert!((m02 - 0.2 * m1).abs() / (0.2 * m1) < 0.01);
        assert!(m0 < m1 * 0.001); // near zero
    }

    #[test]
    fn schedule_and_override_precedence() {
        let mut v = Valve::new(0.001, 0.6, 0.3, Some(vec![[0.0, 0.0], [10.0, 1.0]]));
        assert_eq!(v.get_position(None), 0.3);
        assert_eq!(v.get_position(Some(5.0)), 0.5);
        assert_eq!(v.get_position(Some(50.0)), 1.0);
        v.position_override = Some(0.8);
        assert_eq!(v.get_position(Some(5.0)), 0.8);
    }
}

mod bend {
    use super::*;

    #[test]
    fn k90_spot_checks_match_documented_table() {
        close(Bend::new(0.1, 90.0, 1.0, 0.0).k90(), 0.24, 6);
        close(Bend::new(0.1, 90.0, 1.5, 0.0).k90(), 0.19, 6);
        close(Bend::new(0.1, 90.0, 2.0, 0.0).k90(), 0.17, 6);
        close(Bend::new(0.1, 90.0, 4.0, 0.0).k90(), 0.16, 6);
        close(Bend::new(0.1, 90.0, 6.0, 0.0).k90(), 0.16, 6);
    }

    #[test]
    fn dp_matches_k_rho_v2_over_2_within_0_5_percent_at_fixed_mdot() {
        let (d, angle, r_over_d, rho, mu) = (0.05, 45.0, 2.0, 998.0, 1e-3);
        let bend = Bend::new(d, angle, r_over_d, 0.0);
        let a = bend.area().unwrap();
        let mdot = 0.5;
        let v = mdot / (rho * a);
        let re = (rho * f64::abs(v) * d) / mu;
        let f = bend.friction_factor(re);

        let k_bend = bend.k90() * (angle / 90.0_f64).dpowf(0.85);
        let l_arc = std::f64::consts::PI * d * r_over_d * (angle / 180.0);
        let k_arc = f * (l_arc / d);
        let expected = ((k_bend + k_arc) * rho * v * v.abs()) / 2.0;
        assert!(rel(dp(&bend, mdot, rho, mu), expected) < 0.005);
    }
}

mod area_change {
    use super::*;

    #[test]
    fn expansion_dp_is_bernoulli_rise_minus_borda_carnot_loss() {
        let (rho, a_in, a_out, mdot): (f64, f64, f64, f64) = (998.0, 0.001, 0.002, 0.5);
        let v_in = mdot / (rho * a_in);
        let v_out = mdot / (rho * a_out);
        let k = (1.0 - a_in / a_out).dpowi(2);
        let bernoulli = 0.5 * rho * (v_out * v_out - v_in * v_in);
        let loss = (k * rho * v_in * v_in) / 2.0;
        let expected = bernoulli + loss;
        let d = dp(&AreaChange::new(a_in, a_out), mdot, rho, 1e-3);
        assert!(rel(d, expected) < 0.005);
        assert!(d < 0.0); // pressure rises in from→to for expansion
    }

    #[test]
    fn contraction_dp_is_bernoulli_drop_plus_loss() {
        let (rho, a_in, a_out, mdot): (f64, f64, f64, f64) = (998.0, 0.002, 0.001, 0.5);
        let v_in = mdot / (rho * a_in);
        let v_out = mdot / (rho * a_out);
        let k = 0.5 * (1.0 - a_out / a_in).dpowf(0.75);
        let bernoulli = 0.5 * rho * (v_out * v_out - v_in * v_in);
        let loss = (k * rho * v_out * v_out) / 2.0;
        let d = dp(&AreaChange::new(a_in, a_out), mdot, rho, 1e-3);
        assert!(rel(d, bernoulli + loss) < 0.005);
        assert!(d > 0.0);
    }

    #[test]
    fn reversed_flow_swaps_roles() {
        let (rho, a_in, a_out) = (998.0, 0.001, 0.002);
        let ac = AreaChange::new(a_in, a_out);
        let fwd = dp(&ac, 0.5, rho, 1e-3);
        let rev = dp(&ac, -0.5, rho, 1e-3);
        assert!(fwd < 0.0);
        assert!(rev < 0.0);
        let mirrored = dp(&AreaChange::new(a_out, a_in), 0.5, rho, 1e-3);
        assert!((rev + mirrored).abs() < 1e-9 * mirrored.abs());
        // Magnitudes differ: expansion and contraction have different K factors
        assert!((fwd.abs() - rev.abs()).abs() > 1e-6);
    }
}

mod flow_source_and_regulator {
    use super::*;
    use openflume_core::components::{FlowSource, Regulator};

    #[test]
    fn flow_source_imposes_mdot_with_schedule_and_override() {
        let mut fs = FlowSource::new(0.3, Some(vec![[0.0, 0.0], [1.0, 1.0]]));
        assert_eq!(fs.get_mdot(None), 0.3);
        assert_eq!(fs.get_mdot(Some(0.25)), 0.25);
        fs.mass_flow_override = Some(0.7);
        assert_eq!(fs.get_mdot(Some(0.25)), 0.7);
        assert_eq!(dp(&fs, 0.3, RHO, MU), 0.0);
    }

    #[test]
    fn regulator_residual_holds_set_pressure_and_goes_wide_open_below_it() {
        let reg = Regulator::new(5e5, 0.6 * 0.001);
        // Regulating regime: ample supply, tiny flow → P_down = P_set.
        assert!(reg.residual(1e-3, RHO, 20e5, 5e5).abs() < 1e-6);
        // Supply below the set pressure: follows the orifice-reduced supply.
        let mdot = 0.5;
        let p_up = 3e5;
        let dp_o = mdot * mdot / (2.0 * RHO * (0.6 * 0.001_f64).dpowi(2));
        assert!(reg.residual(mdot, RHO, p_up, p_up - dp_o).abs() < 1e-4);
        assert_eq!(dp(&reg, 1.0, RHO, MU), 0.0);
    }
}

mod relief_valve {
    use super::*;

    const A: f64 = 0.001;
    const CD: f64 = 0.6;
    const CRACK: f64 = 5000.0;
    const FULL_OPEN: f64 = 15000.0;

    fn flow_at(d_p: f64) -> f64 {
        let rv = ReliefValve::new(CRACK, FULL_OPEN, A, CD);
        steady_mdot(&rv, 200000.0, 200000.0 - d_p)
    }

    #[test]
    fn below_crack_leakage_is_below_1e_6_of_open_flow() {
        let open = CD * A * (2.0 * RHO * FULL_OPEN).sqrt();
        assert!(flow_at(1000.0).abs() / open < 1e-6);
    }

    #[test]
    fn above_full_open_matches_orifice_formula_within_1_percent() {
        let d_p = 20000.0;
        assert!(rel(flow_at(d_p), CD * A * (2.0 * RHO * d_p).sqrt()) < 0.01);
    }

    #[test]
    fn midway_effective_area_is_about_half_within_5_percent() {
        let d_p = (CRACK + FULL_OPEN) / 2.0;
        let expected = CD * A * 0.5 * (2.0 * RHO * d_p).sqrt();
        assert!(rel(flow_at(d_p), expected) < 0.05);
    }
}

mod orifice_ideal_gas {
    use super::*;

    const R: f64 = 287.0;
    const GAMMA: f64 = 1.4;
    const T: f64 = 300.0;
    const A: f64 = 1e-4;
    const CD: f64 = 0.6;
    const P_UP: f64 = 5e5;

    #[test]
    fn choked_regime_mdot_is_constant_as_p_down_varies_below_critical() {
        let oc = Orifice::new(A, CD);
        let crit = (2.0_f64 / (GAMMA + 1.0)).dpowf(GAMMA / (GAMMA - 1.0));
        let m1 = oc.mass_flow(P_UP, P_UP * crit * 0.9, T, R, GAMMA);
        let m2 = oc.mass_flow(P_UP, P_UP * crit * 0.5, T, R, GAMMA);
        assert!((m1 - m2).abs() / m1 < 0.001);
        // Closed-form choked flow: Cd A P0 √(γ/(R T0)) (2/(γ+1))^((γ+1)/(2(γ−1)))
        let analytic = CD
            * A
            * P_UP
            * (GAMMA / (R * T)).sqrt()
            * (2.0 / (GAMMA + 1.0)).dpowf((GAMMA + 1.0) / (2.0 * (GAMMA - 1.0)));
        assert!(rel(m2, analytic) < 0.005);
    }

    #[test]
    fn unchoked_point_matches_the_isentropic_formula() {
        let oc = Orifice::new(A, CD);
        let p_down = P_UP * 0.7;
        let m = oc.mass_flow(P_UP, p_down, T, R, GAMMA);
        let isentropic = CD
            * A
            * P_UP
            * (2.0 * GAMMA / ((GAMMA - 1.0) * R * T)).sqrt()
            * ((p_down / P_UP).dpowf(2.0 / GAMMA) - (p_down / P_UP).dpowf((GAMMA + 1.0) / GAMMA))
                .sqrt();
        assert!(rel(m, isentropic) < 1e-9);
    }

    #[test]
    fn falls_back_to_the_bernoulli_closure_for_a_fluid_without_r_gamma() {
        // Incompressible liquid: κ = None ⇒ Y = 1 and the dual-capable
        // Bernoulli pressure drop is the closure.
        let oc = Orifice::new(A, CD);
        let (rho, dp_liq): (f64, f64) = (1000.0, 10000.0);
        let expected = CD * A * (2.0 * rho * dp_liq).sqrt();
        let m = bisect(0.0, 100.0, |m| dp(&oc, m, rho, MU) - dp_liq);
        assert!(rel(m, expected) < 0.005);
        assert!(oc.mass_flow_from_state(2e5, 1.9e5, rho, None) > 0.0);
    }

    #[test]
    fn compressible_unchoked_mdot_converges_to_bernoulli_as_dp_over_p_goes_to_zero() {
        let oc = Orifice::new(A, CD);
        let rho = P_UP / (R * T);
        let small = P_UP * 1e-4;
        let bernoulli = CD * A * (2.0 * rho * small).sqrt();
        let compressible = oc.mass_flow(P_UP, P_UP - small, T, R, GAMMA);
        assert!((compressible - bernoulli).abs() / bernoulli < 1e-3);
    }

    #[test]
    fn orifice_kappa_prefers_gamma_then_speed_of_sound() {
        use openflume_core::components::orifice_kappa;
        let air = IdealGas::air();
        assert_eq!(orifice_kappa(&air, 1e5, 300.0, 1.16), Some(1.4));
        let liquid = openflume_core::fluids::IncompressibleLiquid::water();
        assert_eq!(orifice_kappa(&liquid, 1e5, 300.0, 998.0), None);
    }

    #[test]
    fn residual_pa_is_zero_at_the_expected_flow_either_direction() {
        let oc = Orifice::new(A, CD);
        let rho = P_UP / (R * T);
        let m = oc.mass_flow_from_state(P_UP, 3.5e5, rho, Some(GAMMA));
        assert!(oc.residual_pa(m, P_UP, 3.5e5, rho, Some(GAMMA)).abs() < 1e-6);
        assert!(oc.residual_pa(-m, 3.5e5, P_UP, rho, Some(GAMMA)).abs() < 1e-6);
        // dead end: zero flow at equal pressures
        assert_eq!(oc.residual_pa(0.0, 4e5, 4e5, rho, Some(GAMMA)), 0.0);
    }
}

mod orifice_expansibility_y {
    use super::*;

    const A: f64 = 1e-4;
    const CD: f64 = 0.6;

    #[test]
    fn is_1_when_kappa_is_omitted_or_r_goes_to_1() {
        assert_eq!(expansibility_y(0.7, None), 1.0);
        close(expansibility_y(0.999999, Some(1.4)), 1.0, 5);
        assert_eq!(expansibility_y(1.0, Some(1.4)), 1.0);
    }

    #[test]
    fn recovers_bernoulli_when_kappa_is_omitted() {
        let oc = Orifice::new(A, CD);
        let expected = CD * A * (2.0 * 1000.0 * (2e5_f64 - 1.9e5)).sqrt();
        close(
            oc.mass_flow_from_state(2e5, 1.9e5, 1000.0, None),
            expected,
            12,
        );
    }

    #[test]
    fn matches_the_ideal_gas_mass_flow_convenience_at_the_same_state() {
        let oc = Orifice::new(A, CD);
        let (r, gamma, t, p_up, p_down) = (287.0, 1.4, 300.0, 5e5, 3.5e5);
        let rho = p_up / (r * t);
        let via_y = oc.mass_flow_from_state(p_up, p_down, rho, Some(gamma));
        let via_ideal = oc.mass_flow(p_up, p_down, t, r, gamma);
        assert!((via_y - via_ideal).abs() / via_ideal < 1e-12);
    }

    #[test]
    fn chokes_further_back_pressure_drop_does_not_change_mdot() {
        let oc = Orifice::new(A, CD);
        let (kappa, rho, p_up) = (1.4, 5.8, 5e5);
        let r_crit = critical_pressure_ratio(kappa);
        let m1 = oc.mass_flow_from_state(p_up, p_up * r_crit * 0.9, rho, Some(kappa));
        let m2 = oc.mass_flow_from_state(p_up, p_up * r_crit * 0.2, rho, Some(kappa));
        assert!((m1 - m2).abs() / m1 < 1e-12);
    }
}

mod heated_pipe {
    use super::*;

    const CP: f64 = 4182.0;
    const T_IN: f64 = 300.0;
    const T_WALL: f64 = 350.0;

    fn pipe(ua: f64) -> HeatedPipe {
        HeatedPipe::new(
            2.0,
            0.02,
            1e-5,
            0.0,
            ua,
            T_WALL,
            None,
            None,
            miropolskii_pipe_h_stub,
        )
    }

    /// The branch heat is exactly the ε-NTU effectiveness formula, so the node
    /// energy balance `Q = ṁ cp (T_out − T_in)` reproduces
    /// `T_out = T_wall − (T_wall − T_in) exp(−NTU)` (the network case solves
    /// for ṁ; here ṁ is given).
    #[test]
    fn heat_matches_the_effectiveness_formula_for_small_and_large_ua() {
        for ua in [50.0, 5000.0, 10000.0] {
            for mdot in [0.05, 0.4, 1.3] {
                let hp = pipe(ua);
                let q = hp.branch_heat(mdot, T_IN, CP, None, None, None).unwrap();
                let t_out = T_IN + q / (mdot * CP);
                let ntu = ua / (mdot * CP);
                let expected = T_WALL - (T_WALL - T_IN) * math::exp(-ntu);
                assert!(
                    ((t_out - expected) / expected).abs() < 1e-12,
                    "ua={ua} mdot={mdot}"
                );
            }
        }
        // Large UA drives T_out close to T_wall
        let t_out = T_IN
            + pipe(10000.0)
                .branch_heat(0.2, T_IN, CP, None, None, None)
                .unwrap()
                / (0.2 * CP);
        assert!((t_out - T_WALL).abs() / T_WALL < 0.002);
    }

    #[test]
    fn zero_flow_gives_zero_heat_even_for_zero_ua() {
        assert_eq!(
            pipe(0.0)
                .branch_heat(0.0, T_IN, CP, None, None, None)
                .unwrap(),
            0.0
        );
        assert_eq!(
            pipe(50.0)
                .branch_heat(0.0, T_IN, CP, None, None, None)
                .unwrap(),
            0.0
        );
    }

    #[test]
    fn hydraulics_are_the_inner_pipes_and_it_is_a_pipe_for_the_solver() {
        let hp = pipe(50.0);
        let p = hp.as_pipe().unwrap();
        assert_eq!(dp(&hp, 0.3, RHO, MU), dp(p, 0.3, RHO, MU));
        assert!(hp.supports_dual());
        assert!(hp.has_branch_heat());
    }
}

/// Network-level cases of `components2.test.ts` (`solve_steady` /
/// `solve_transient`).
mod network {
    use super::*;
    use serde_json::{Value, json};

    fn make(fluid: Value, nodes: Value, branches: Value) -> openflume_core::schema::NetworkConfig {
        decode_network_config(&json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": fluid, "nodes": nodes, "branches": branches
        }))
        .unwrap()
    }

    fn water() -> Value {
        json!({ "model": "incompressible", "preset": "water" })
    }

    fn air() -> Value {
        json!({ "model": "idealGas", "preset": "air" })
    }

    fn two_nodes(p_a: f64, p_b: f64, t: f64) -> Value {
        json!([
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": p_a, "temperature": t },
            { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": p_b, "temperature": t }
        ])
    }

    fn solve(c: &openflume_core::schema::NetworkConfig) -> openflume_core::schema::SteadyResult {
        let r = openflume_core::solver::solve_steady(c, Default::default()).unwrap();
        assert!(r.converged);
        r
    }

    #[test]
    fn bend_converges_in_a_simple_network() {
        let c = make(
            water(),
            two_nodes(200000.0, 190000.0, 300.0),
            json!([{ "id": "b1", "from": "A", "to": "B",
            "component": { "type": "bend", "diameter": 0.05, "angle": 90, "rOverD": 2, "roughness": 1e-5 } }]),
        );
        assert!(solve(&c).branches["b1"].mdot.abs() > 0.0);
    }

    #[test]
    fn area_change_converges_in_a_simple_network() {
        // A contraction: the static pressure falls in the flow direction.
        let c = make(
            water(),
            two_nodes(200000.0, 190000.0, 300.0),
            json!([{ "id": "a1", "from": "A", "to": "B",
            "component": { "type": "areaChange", "areaIn": 0.002, "areaOut": 0.001 } }]),
        );
        assert!(solve(&c).branches["a1"].mdot > 0.0);
    }

    #[test]
    fn flow_source_imposed_mdot_appears_exactly_regardless_of_dp_sign() {
        let mut c = make(
            water(),
            two_nodes(200000.0, 200000.0, 300.0),
            json!([{ "id": "fs", "from": "A", "to": "B",
            "component": { "type": "flowSource", "massFlow": 0.3 } }]),
        );
        c.settings.tolerance = 1e-12;
        assert!((solve(&c).branches["fs"].mdot - 0.3).abs() < 1e-12);
    }

    #[test]
    fn flow_source_schedule_works_in_transient() {
        let (dt, end) = (0.1, 1.0);
        let c = decode_network_config(&json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": water(), "nodes": two_nodes(200000.0, 190000.0, 300.0),
            "branches": [{ "id": "fs", "from": "A", "to": "B",
                "component": { "type": "flowSource", "massFlow": 0, "massFlowSchedule": [[0, 0.1], [end, 0.5]] } }]
        }))
        .unwrap();
        let res = openflume_core::transient::solve_transient(&c, Default::default()).unwrap();
        assert!(res.converged);
        for i in 1..res.times.len() {
            let expected = 0.1 + (0.5 - 0.1) * (res.times[i] / end);
            assert!((res.branches["fs"].mdot[i] - expected).abs() < 1e-5);
        }
    }

    fn regulator_net(
        p_supply: f64,
        p_set: f64,
        mid_p: f64,
        max_cd_a: f64,
        a_o: f64,
        cd: f64,
    ) -> openflume_core::schema::NetworkConfig {
        make(
            water(),
            json!([
                { "id": "SUP", "type": "boundary", "x": 0, "y": 0, "pressure": p_supply, "temperature": 300 },
                { "id": "MID", "type": "internal", "x": 1, "y": 0, "pressure": mid_p, "temperature": 300 },
                { "id": "OUT", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 300 }
            ]),
            json!([
                { "id": "reg", "from": "SUP", "to": "MID", "component": { "type": "regulator", "setPressure": p_set, "maxCdA": max_cd_a } },
                { "id": "o1", "from": "MID", "to": "OUT", "component": { "type": "orifice", "area": a_o, "cd": cd } }
            ]),
        )
    }

    #[test]
    fn regulator_holds_downstream_pressure_at_set_pressure() {
        let (p_set, a_o, cd) = (5e5, 0.001, 0.6);
        let res = solve(&regulator_net(20e5, p_set, p_set, cd * a_o * 2.0, a_o, cd));
        assert!((res.nodes["MID"].pressure - p_set).abs() / p_set < 0.005);
    }

    #[test]
    fn regulator_goes_wide_open_when_supply_is_below_set_pressure() {
        let (p_supply, p_set, p_out, a_o, cd) = (3e5, 5e5, 1e5, 0.001, 0.6);
        let max_cd_a = cd * a_o * 2.0;
        let res = solve(&regulator_net(
            p_supply,
            p_set,
            p_supply * 0.5,
            max_cd_a,
            a_o,
            cd,
        ));
        assert!(res.nodes["MID"].pressure < p_supply);
        // Hand calc: series orifice with maxCdA + fixed orifice.
        let rho = 998.0;
        let f = |m: f64| {
            (m * m.abs()) / (2.0 * rho * max_cd_a * max_cd_a)
                + (m * m.abs()) / (2.0 * rho * (cd * a_o).dpowi(2))
                - (p_supply - p_out)
        };
        let (mut lo, mut hi) = (0.001, 10.0);
        while f(lo) > 0.0 {
            lo *= 0.5;
        }
        while f(hi) < 0.0 {
            hi *= 2.0;
        }
        let expected = bisect(lo, hi, f);
        assert!((res.branches["reg"].mdot - expected).abs() / expected.abs() < 0.01);
    }

    const R: f64 = 287.0;
    const GAMMA: f64 = 1.4;
    const T: f64 = 300.0;
    const A: f64 = 1e-4;
    const CD: f64 = 0.6;
    const P_UP: f64 = 5e5;

    fn orifice_net(fluid: Value, p_up: f64, p_down: f64) -> openflume_core::schema::NetworkConfig {
        make(
            fluid,
            two_nodes(p_up, p_down, T),
            json!([{ "id": "oc", "from": "A", "to": "B",
            "component": { "type": "orifice", "area": A, "cd": CD } }]),
        )
    }

    #[test]
    fn orifice_ideal_gas_network_unchoked_matches_isentropic_formula() {
        let p_down = P_UP * 0.7;
        let expected = Orifice::new(A, CD).mass_flow(P_UP, p_down, T, R, GAMMA);
        let res = solve(&orifice_net(air(), P_UP, p_down));
        assert!((res.branches["oc"].mdot - expected).abs() / expected < 0.005);
    }

    #[test]
    fn orifice_ideal_gas_network_choked_mdot_constant_below_critical() {
        let crit = (2.0_f64 / (GAMMA + 1.0)).dpowf(GAMMA / (GAMMA - 1.0));
        let r1 = solve(&orifice_net(air(), P_UP, P_UP * crit * 0.9));
        let r2 = solve(&orifice_net(air(), P_UP, P_UP * crit * 0.5));
        assert!(
            (r1.branches["oc"].mdot - r2.branches["oc"].mdot).abs() / r1.branches["oc"].mdot
                < 0.001
        );
    }

    #[test]
    fn orifice_ideal_gas_network_choked_matches_analytical() {
        let crit = (2.0_f64 / (GAMMA + 1.0)).dpowf(GAMMA / (GAMMA - 1.0));
        let p_down = P_UP * crit * 0.5;
        let expected = Orifice::new(A, CD).mass_flow(P_UP, p_down, T, R, GAMMA);
        let res = solve(&orifice_net(air(), P_UP, p_down));
        assert!((res.branches["oc"].mdot - expected).abs() / expected < 0.005);
    }

    #[test]
    fn orifice_incompressible_network_falls_back_to_bernoulli() {
        let expected = CD * A * (2.0 * 1000.0 * (200000.0_f64 - 190000.0)).sqrt();
        let c = orifice_net(water(), 200000.0, 190000.0);
        assert!(openflume_core::validate::validate_network(&c).is_empty());
        let res = solve(&c);
        assert!((res.branches["oc"].mdot - expected).abs() / expected < 0.005);
    }

    #[test]
    fn lone_gas_orifice_is_independent_of_momentum_flux_and_kinetic_energy() {
        let mdots: Vec<f64> = [(false, false), (true, false), (false, true), (true, true)]
            .iter()
            .map(|(mf, ke)| {
                let mut c = orifice_net(air(), 5e5, 101325.0);
                c.settings.max_iterations = 200;
                c.settings.momentum_flux = Some(*mf);
                c.settings.kinetic_energy = Some(*ke);
                solve(&c).branches["oc"].mdot
            })
            .collect();
        for m in &mdots {
            assert!((m - mdots[0]).abs() / mdots[0] < 1e-9);
        }
    }

    fn heated_pipe_net(ua: f64) -> openflume_core::schema::NetworkConfig {
        make(
            water(),
            json!([
                { "id": "IN", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "OUT", "type": "internal", "x": 1, "y": 0, "pressure": 190000, "temperature": 300 },
                { "id": "AMB", "type": "boundary", "x": 2, "y": 0, "pressure": 180000, "temperature": 300 }
            ]),
            json!([
                { "id": "hp", "from": "IN", "to": "OUT", "component": { "type": "heatedPipe", "length": 2, "diameter": 0.02,
                    "roughness": 1e-5, "ua": ua, "wallTemperature": 350 } },
                { "id": "o1", "from": "OUT", "to": "AMB", "component": { "type": "orifice", "area": 0.001, "cd": 0.6 } }
            ]),
        )
    }

    const CP: f64 = 4182.0;
    const T_IN: f64 = 300.0;
    const T_WALL: f64 = 350.0;

    #[test]
    fn heated_pipe_network_steady_t_out_matches_effectiveness_formula() {
        for ua in [50.0, 5000.0] {
            let res = solve(&heated_pipe_net(ua));
            let m = res.branches["hp"].mdot;
            let t_out = res.nodes["OUT"].temperature;
            let ntu = ua / (m * CP);
            let expected = T_WALL - (T_WALL - T_IN) * (-ntu).dexp();
            let expected_q = m * CP * (expected - T_IN);
            assert!((t_out - expected).abs() / expected < 0.002, "ua {ua}");
            // Energy conservation: Q added equals ṁ·cp·ΔT.
            let q = m * CP * (t_out - T_IN);
            assert!((q - expected_q).abs() / expected_q < 0.001, "ua {ua}");
        }
    }

    #[test]
    fn heated_pipe_network_large_ua_drives_t_out_close_to_t_wall() {
        let ua = 10000.0;
        let res = solve(&heated_pipe_net(ua));
        let ntu = ua / (res.branches["hp"].mdot * CP);
        let expected = T_WALL - (T_WALL - T_IN) * (-ntu).dexp();
        assert!((res.nodes["OUT"].temperature - expected).abs() / expected < 0.002);
    }
}
