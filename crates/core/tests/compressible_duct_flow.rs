//! Port of `compressibleDuctFlow.test.ts`: compressible duct-flow validation —
//! recreation of the NASA TFAWS-2007 GFSSP verification paper (Bandyopadhyay &
//! Majumdar, "Modeling of Compressible Flow with Friction and Heat Transfer
//! using GFSSP", NTRS 20070036728): Fanno, Rayleigh, combined friction + heat,
//! and converging–diverging nozzle flow with and without heat, against RK4
//! integrals of the generalized 1-D compressible-flow ODE (paper eqs. 3–6,
//! Shapiro influence coefficients):
//!
//!   dM/dx = M(1 + (γ−1)/2·M²)/(1−M²) ·
//!           [ (γM²/2)(f/D) + (1+γM²)/(2T₀)·dT₀/dx − (1/A)·dA/dx ]
//!   dT₀/dx = q·πD/(ṁ·cp)
//!
//! Fluid: nitrogen as ideal gas (γ = 1.4, R = 296.8 J/kg·K), as in the paper.
//! Case 1 geometry reproduces the paper exactly: with M₁ = 0.5, f = 0.002,
//! D = 6 in the Fanno critical length (paper eq. 7) is 3207 in.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use openflume_core::math::DetMath;

mod support;

use openflume_core::schema::{NetworkConfig, SteadyResult};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::cfg;

const GAMMA: f64 = 1.4;
const R_N2: f64 = 296.8; // J/kg·K
const CP: f64 = (GAMMA * R_N2) / (GAMMA - 1.0); // 1038.8 J/kg·K
const MU_N2: f64 = 1.78e-5; // Pa·s (unused with fixed f, needed by the model)

const PSI: f64 = 6894.757; // Pa
const INCH: f64 = 0.0254; // m
const BTU: f64 = 1055.056; // J

const P1: f64 = 50.0 * PSI; // 344 738 Pa (paper: 50 psia)
fn t1() -> f64 {
    ((80.0 - 32.0) * 5.0) / 9.0 + 273.15 // 299.817 K (paper: 80 °F)
}
const D_PIPE: f64 = 6.0 * INCH; // 0.1524 m (paper: 6 in)

/* ---- analytical reference: RK4 of the generalized 1-D ODE ---- */

struct DuctDef {
    d: Box<dyn Fn(f64) -> f64>,
    dd_dx: Box<dyn Fn(f64) -> f64>,
    /// Constant Darcy friction factor.
    f: f64,
    /// Constant wall heat flux [W/m²] (0 = adiabatic).
    q: f64,
    p1: f64,
    t1: f64,
    m1: f64,
}

fn area_of(d: f64) -> f64 {
    (std::f64::consts::PI / 4.0) * d * d
}

fn sound_speed(t: f64) -> f64 {
    (GAMMA * R_N2 * t).sqrt()
}

fn analytic_mdot(d: &DuctDef) -> f64 {
    let rho1 = d.p1 / (R_N2 * d.t1);
    rho1 * d.m1 * sound_speed(d.t1) * area_of((d.d)(0.0))
}

#[derive(Clone, Copy)]
struct DuctStation {
    m: f64,
    t0: f64,
    t: f64,
    p: f64,
}

/// Integrate from x = 0 through the sorted station list `xs` (xs[0] = 0), RK4
/// with `substeps` steps per interval; stops early (choking) if M reaches
/// `m_max`, and the returned vector then holds only the stations reached.
fn integrate_duct(d: &DuctDef, xs: &[f64], substeps: usize, m_max: f64) -> Vec<DuctStation> {
    let mdot = analytic_mdot(d);
    let t0_in = d.t1 * (1.0 + ((GAMMA - 1.0) / 2.0) * d.m1 * d.m1);
    let a0 = area_of((d.d)(0.0));
    let rhs = |x: f64, m: f64, t0: f64| -> (f64, f64) {
        let dd = (d.d)(x);
        let a = area_of(dd);
        let da_dx = (std::f64::consts::PI / 2.0) * dd * (d.dd_dx)(x);
        let dt0_dx = (d.q * std::f64::consts::PI * dd) / (mdot * CP);
        let m2 = m * m;
        let coeff = (m * (1.0 + ((GAMMA - 1.0) / 2.0) * m2)) / (1.0 - m2);
        let dm_dx = coeff
            * (((GAMMA * m2) / 2.0) * (d.f / dd) + ((1.0 + GAMMA * m2) / (2.0 * t0)) * dt0_dx
                - da_dx / a);
        (dm_dx, dt0_dx)
    };
    let station = |x: f64, m: f64, t0: f64| {
        let t = t0 / (1.0 + ((GAMMA - 1.0) / 2.0) * m * m);
        let p = d.p1 * ((a0 * d.m1) / (area_of((d.d)(x)) * m)) * (t / d.t1).sqrt();
        DuctStation { m, t0, t, p }
    };
    let (mut m, mut t0) = (d.m1, t0_in);
    let mut out = vec![station(0.0, m, t0)];
    for i in 1..xs.len() {
        let h = (xs[i] - xs[i - 1]) / substeps as f64;
        let mut x = xs[i - 1];
        let mut choked = false;
        for _ in 0..substeps {
            let (k1m, k1t) = rhs(x, m, t0);
            let (k2m, k2t) = rhs(x + h / 2.0, m + (h / 2.0) * k1m, t0 + (h / 2.0) * k1t);
            let (k3m, k3t) = rhs(x + h / 2.0, m + (h / 2.0) * k2m, t0 + (h / 2.0) * k2t);
            let (k4m, k4t) = rhs(x + h, m + h * k3m, t0 + h * k3t);
            m += (h / 6.0) * (k1m + 2.0 * k2m + 2.0 * k3m + k4m);
            t0 += (h / 6.0) * (k1t + 2.0 * k2t + 2.0 * k3t + k4t);
            x += h;
            if !(m < m_max) {
                choked = true;
                break;
            }
        }
        if choked {
            break;
        }
        out.push(station(xs[i], m, t0));
    }
    out
}

fn integrate(d: &DuctDef, xs: &[f64]) -> Vec<DuctStation> {
    integrate_duct(d, xs, 4000, 0.9995)
}

/* Fanno closed forms (paper eq. 7) */

/// f·L*/D as a function of Mach number (Darcy f).
fn fanno_f_lstar_over_d(m: f64) -> f64 {
    let m2 = m * m;
    (1.0 - m2) / (GAMMA * m2)
        + ((1.0 + GAMMA) / (2.0 * GAMMA))
            * (((1.0 + GAMMA) * m2) / (2.0 + (GAMMA - 1.0) * m2)).dln()
}

fn fanno_p_over_pstar(m: f64) -> f64 {
    (1.0 / m) * ((GAMMA + 1.0) / (2.0 + (GAMMA - 1.0) * m * m)).sqrt()
}

/* Rayleigh closed forms */

fn rayleigh_t0_over_t0star(m: f64) -> f64 {
    let m2 = m * m;
    ((GAMMA + 1.0) * m2 * (2.0 + (GAMMA - 1.0) * m2)) / (1.0 + GAMMA * m2).dpowi(2)
}

fn rayleigh_p_over_pstar(m: f64) -> f64 {
    (GAMMA + 1.0) / (1.0 + GAMMA * m * m)
}

/// Cosine-clustered stations on [0, L]: dense at both ends (paper Fig. 3).
fn cosine_grid(l: f64, n: usize) -> Vec<f64> {
    let mut xs: Vec<f64> = (0..=n)
        .map(|i| (l / 2.0) * (1.0 - (std::f64::consts::PI * i as f64 / n as f64).dcos()))
        .collect();
    xs[0] = 0.0;
    xs[n] = l;
    xs
}

struct DuctNetworkOptions {
    exit_p: f64,
    exit_t: f64,
    guess: Option<(Vec<f64>, Vec<f64>)>,
    initial_mdot: Option<f64>,
    tolerance: Option<f64>,
    relaxation: Option<f64>,
}

impl DuctNetworkOptions {
    fn new(exit_p: f64, exit_t: f64) -> Self {
        Self {
            exit_p,
            exit_t,
            guess: None,
            initial_mdot: None,
            tolerance: None,
            relaxation: None,
        }
    }
}

/// The 1-D duct as a chain of pipe branches between stations `xs`, with
/// momentumFlux + kineticEnergy on, constant Darcy f, tapered segments where D
/// varies, and per-node heat inputs equivalent to the constant wall flux q.
fn build_duct_network(d: &DuctDef, xs: &[f64], opts: &DuctNetworkOptions) -> Value {
    let n = xs.len() - 1;
    // Control volume of internal node i spans the midpoints of the adjacent
    // segments; the two boundary half-cells fold into the first/last internal
    // nodes so the total equals q·π·∫D dx exactly.
    let cv_heat = |i: usize| -> f64 {
        if d.q == 0.0 {
            return 0.0;
        }
        let mut lo = (xs[i - 1] + xs[i]) / 2.0;
        let mut hi = (xs[i] + xs[i + 1]) / 2.0;
        if i == 1 {
            lo = xs[0];
        }
        if i == n - 1 {
            hi = xs[n];
        }
        d.q * std::f64::consts::PI * (d.d)((lo + hi) / 2.0) * (hi - lo)
    };
    let nodes: Vec<Value> = (0..=n)
        .map(|i| {
            let frac = xs[i] / xs[n];
            let p_guess = opts.guess.as_ref().map_or(d.p1 + (opts.exit_p - d.p1) * frac, |g| g.0[i]);
            let t_guess = opts.guess.as_ref().map_or(d.t1, |g| g.1[i]);
            if i == 0 {
                json!({ "id": "n0", "type": "boundary", "x": 0, "y": 0, "pressure": d.p1, "temperature": d.t1 })
            } else if i == n {
                json!({ "id": format!("n{i}"), "type": "boundary", "x": i, "y": 0, "pressure": opts.exit_p, "temperature": opts.exit_t })
            } else {
                let mut v = json!({ "id": format!("n{i}"), "type": "internal", "x": i, "y": 0, "pressure": p_guess, "temperature": t_guess });
                if d.q != 0.0 {
                    v["heatInput"] = json!(cv_heat(i));
                }
                v
            }
        })
        .collect();
    let branches: Vec<Value> = (0..n)
        .map(|i| {
            let (d_in, d_out) = ((d.d)(xs[i]), (d.d)(xs[i + 1]));
            let mut comp = json!({ "type": "pipe", "length": xs[i + 1] - xs[i], "diameter": d_in, "roughness": 0, "frictionFactor": d.f });
            if (d_out - d_in).abs() > 1e-12 {
                comp["diameterOut"] = json!(d_out);
            }
            let mut b = json!({ "id": format!("b{i}"), "from": format!("n{i}"), "to": format!("n{}", i + 1), "component": comp });
            if let Some(m) = opts.initial_mdot {
                b["initialMdot"] = json!(m);
            }
            b
        })
        .collect();
    json!({
        "meta": { "name": "compressible duct validation", "version": 2 },
        "settings": { "mode": "steady", "tolerance": opts.tolerance.unwrap_or(1e-6), "maxIterations": 300,
            "relaxation": opts.relaxation.unwrap_or(1.0), "momentumFlux": true, "kineticEnergy": true },
        "fluid": { "model": "idealGas", "params": { "R": R_N2, "gamma": GAMMA, "mu": MU_N2, "cp": CP } },
        "nodes": nodes, "branches": branches
    })
}

fn node_mach(mdot: f64, rho: f64, t: f64, d: f64) -> f64 {
    mdot / (rho * area_of(d) * sound_speed(t))
}

fn solve_duct_cfg(config: NetworkConfig) -> SteadyResult {
    assert_eq!(validate_network(&config), Vec::<String>::new());
    let res = support::solve::steady(&config);
    assert!(res.converged);
    res
}

fn solve_duct(doc: &Value) -> SteadyResult {
    solve_duct_cfg(cfg(doc.clone()))
}

fn with_scheme_central(doc: &Value) -> Value {
    let mut v = doc.clone();
    v["settings"]["momentumFluxScheme"] = json!("central");
    v
}

struct ProfileTolerances {
    p: f64,
    t: f64,
    m: f64,
    m_skip_above: Option<f64>,
}

fn compare_profiles(
    res: &SteadyResult,
    d: &DuctDef,
    xs: &[f64],
    analytic: &[DuctStation],
    tol: &ProfileTolerances,
) {
    let mdot = res.branches["b0"].mdot;
    for i in 1..xs.len() - 1 {
        if i >= analytic.len() {
            break;
        }
        let a = analytic[i];
        if tol.m_skip_above.is_some_and(|s| a.m > s) {
            continue;
        }
        let node = &res.nodes[format!("n{i}").as_str()];
        let m = node_mach(mdot, node.density, node.temperature, (d.d)(xs[i]));
        let at = format!("x={:.2} m (analytic M={:.3})", xs[i], a.m);
        assert!(
            (node.pressure - a.p).abs() / a.p < tol.p,
            "P at {at}: {} vs {}",
            node.pressure,
            a.p
        );
        assert!(
            (node.temperature - a.t).abs() / a.t < tol.t,
            "T at {at}: {} vs {}",
            node.temperature,
            a.t
        );
        assert!(
            (m - a.m).abs() / a.m < tol.m,
            "Mach at {at}: {m} vs {}",
            a.m
        );
    }
}

fn pipe_duct(f: f64, q: f64, m1: f64) -> DuctDef {
    DuctDef {
        d: Box::new(|_| D_PIPE),
        dd_dx: Box::new(|_| 0.0),
        f,
        q,
        p1: P1,
        t1: t1(),
        m1,
    }
}

fn guess_from(analytic: &[DuctStation], n: usize) -> (Vec<f64>, Vec<f64>) {
    (
        (0..n)
            .map(|i| analytic[i.min(analytic.len() - 1)].p)
            .collect(),
        (0..n)
            .map(|i| analytic[i.min(analytic.len() - 1)].t)
            .collect(),
    )
}

/* ====================== Case 1 — Fanno flow ====================== */

mod case_1_fanno_flow {
    use super::*;

    const F: f64 = 0.002;
    const M1: f64 = 0.5;

    fn l_star() -> f64 {
        (D_PIPE / F) * fanno_f_lstar_over_d(M1)
    }

    struct Fixture {
        duct: DuctDef,
        xs: Vec<f64>,
        analytic: Vec<DuctStation>,
        exit_p: f64,
        exit_t: f64,
        config: Value,
        res: SteadyResult,
    }

    fn fixture() -> Fixture {
        let duct = pipe_duct(F, 0.0, M1);
        let xs = cosine_grid(l_star(), 20); // 21 nodes, clustered at inlet and exit
        let analytic = integrate(&duct, &xs);
        let exit_p = P1 / fanno_p_over_pstar(M1); // p* — choked-exit pressure BC
        // Sonic static temperature at the choked exit (T0 conserved — Fanno).
        let t0_in = t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * M1 * M1);
        let exit_t = t0_in / (1.0 + (GAMMA - 1.0) / 2.0);
        let mut o = DuctNetworkOptions::new(exit_p, exit_t);
        o.initial_mdot = Some(analytic_mdot(&duct));
        o.relaxation = Some(0.5);
        o.guess = Some(guess_from(&analytic, xs.len()));
        let config = build_duct_network(&duct, &xs, &o);
        let res = solve_duct(&config);
        Fixture {
            duct,
            xs,
            analytic,
            exit_p,
            exit_t,
            config,
            res,
        }
    }

    #[test]
    fn critical_length_reproduces_the_papers_3207_in() {
        assert!(l_star() / INCH > 3200.0);
        assert!(l_star() / INCH < 3214.0);
    }

    #[test]
    fn mass_flow_matches_the_analytical_choked_flow_rate_upwind_scheme_accuracy_central_under_1_percent()
     {
        // Default limited-upwind momentum faces are first-order at the choking
        // cell — GFSSP-class accuracy.  TS measured 2.1 %.
        let fx = fixture();
        let want = analytic_mdot(&fx.duct);
        assert!((fx.res.branches["b0"].mdot - want).abs() / want < 0.04);
        // The central endpoint scheme is the exact integral balance (sub-1 %).
        let central = solve_duct(&with_scheme_central(&fx.config));
        assert!((central.branches["b0"].mdot - want).abs() / want < 0.01);
    }

    #[test]
    fn static_p_t_and_mach_profiles_match_the_analytical_fanno_solution() {
        let fx = fixture();
        compare_profiles(
            &fx.res,
            &fx.duct,
            &fx.xs,
            &fx.analytic,
            &ProfileTolerances {
                p: 0.03,
                t: 0.02,
                m: 0.05,
                m_skip_above: Some(0.95),
            },
        );
    }

    #[test]
    fn stagnation_temperature_is_conserved_along_the_adiabatic_pipe() {
        let fx = fixture();
        let mdot = fx.res.branches["b0"].mdot;
        let t0_in = t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * M1 * M1);
        for i in 1..fx.xs.len() - 1 {
            let node = &fx.res.nodes[format!("n{i}").as_str()];
            let m = node_mach(mdot, node.density, node.temperature, D_PIPE);
            let t0 = node.temperature * (1.0 + ((GAMMA - 1.0) / 2.0) * m * m);
            assert!((t0 - t0_in).abs() / t0_in < 0.01, "i={i}");
        }
    }

    #[test]
    fn reports_branch_mach_numbers_rising_toward_1_at_the_exit() {
        let fx = fixture();
        let machs: Vec<f64> = (0..fx.xs.len() - 1)
            .map(|j| fx.res.branches[format!("b{j}").as_str()].mach.unwrap())
            .collect();
        assert!(machs.iter().all(|m| *m > 0.0));
        for j in 1..machs.len() {
            assert!(machs[j] > machs[j - 1], "j={j}");
        }
        assert!(machs[0] > 0.45 && machs[0] < 0.55);
        assert!(*machs.last().unwrap() > 0.8);
    }

    /// Regression: a uniform 20-segment Fanno duct solved with the CENTRAL
    /// momentum faces from a cold start (linear pressure ramp, inlet
    /// temperature, no flow guess) converged onto an expansion-shock root and
    /// reported "converged" with no warning; the second-law audit now rejects
    /// it and re-seeding walks the jump out of the duct.
    #[test]
    fn cold_start_central_solve_does_not_stop_on_an_expansion_shock_root() {
        let fx = fixture();
        let duct = pipe_duct(F, 0.0, M1);
        let xs_u: Vec<f64> = (0..=20).map(|i| (l_star() * i as f64) / 20.0).collect();
        for relaxation in [0.5, 0.7, 0.9, 1.0] {
            let mut o = DuctNetworkOptions::new(fx.exit_p, fx.exit_t);
            o.relaxation = Some(relaxation);
            let cold = with_scheme_central(&build_duct_network(&duct, &xs_u, &o));
            let r = solve_duct(&cold);
            assert!(
                r.warnings.as_ref().is_none_or(Vec::is_empty),
                "relax {relaxation}: {:?}",
                r.warnings
            );
            let mdot = r.branches["b0"].mdot;
            assert!(
                (mdot - analytic_mdot(&duct)).abs() / analytic_mdot(&duct) < 0.002,
                "relax {relaxation}"
            );
            // Subsonic everywhere inside the duct, Mach rising monotonically.
            let mut prev = 0.0;
            for i in 1..20 {
                let n = &r.nodes[format!("n{i}").as_str()];
                let m = node_mach(mdot, n.density, n.temperature, D_PIPE);
                assert!(m < 1.0 && m > prev, "relax {relaxation} i={i}: M={m}");
                prev = m;
            }
        }
    }
}

/* ====================== Case 2 — Rayleigh flow ====================== */

mod case_2_rayleigh_flow {
    use super::*;

    const M1: f64 = 0.46;
    fn l() -> f64 {
        3207.0 * INCH
    }

    struct Fixture {
        duct: DuctDef,
        xs: Vec<f64>,
        analytic: Vec<DuctStation>,
        mdot_an: f64,
        q_total: f64,
        config: Value,
        res: SteadyResult,
    }

    fn fixture() -> Fixture {
        // The analytically-choking heat rate from the Rayleigh relations (lands
        // within ~1 % of the paper's 2088 Btu/s: the paper's unit constants).
        let t0_in = t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * M1 * M1);
        let t0_star = t0_in / rayleigh_t0_over_t0star(M1);
        let mdot_an = (P1 / (R_N2 * t1())) * M1 * sound_speed(t1()) * area_of(D_PIPE);
        let q_total = mdot_an * CP * (t0_star - t0_in);
        let duct = pipe_duct(0.0, q_total / (std::f64::consts::PI * D_PIPE * l()), M1);
        let xs = cosine_grid(l(), 20);
        let analytic = integrate(&duct, &xs);
        let exit_p = P1 / rayleigh_p_over_pstar(M1); // p* at the choked exit
        let exit_t = t0_star / (1.0 + (GAMMA - 1.0) / 2.0); // sonic static T*
        let mut o = DuctNetworkOptions::new(exit_p, exit_t);
        o.initial_mdot = Some(mdot_an);
        o.relaxation = Some(0.5);
        o.guess = Some(guess_from(&analytic, xs.len()));
        let config = build_duct_network(&duct, &xs, &o);
        let res = solve_duct(&config);
        Fixture {
            duct,
            xs,
            analytic,
            mdot_an,
            q_total,
            config,
            res,
        }
    }

    #[test]
    fn the_choking_heat_rate_reproduces_the_papers_2088_btu_s_within_2_percent() {
        let fx = fixture();
        assert!((fx.q_total / BTU - 2088.0).abs() / 2088.0 < 0.02);
    }

    #[test]
    fn mass_flow_matches_the_analytical_value_upwind_scheme_accuracy_central_under_1_percent() {
        // TS measured 3.5 % under the default limited-upwind faces.
        let fx = fixture();
        assert!((fx.res.branches["b0"].mdot - fx.mdot_an).abs() / fx.mdot_an < 0.05);
        let central = solve_duct(&with_scheme_central(&fx.config));
        assert!((central.branches["b0"].mdot - fx.mdot_an).abs() / fx.mdot_an < 0.01);
    }

    #[test]
    fn static_p_t_and_mach_profiles_match_the_analytical_rayleigh_solution_within_the_papers_5_percent()
     {
        // The last interior station sits at analytic M = 0.945; the node-lumped
        // heat allocation chokes the discrete solution one node early there —
        // the near-choking discrepancy the paper reports — so stations beyond
        // M = 0.92 are excluded.
        let fx = fixture();
        compare_profiles(
            &fx.res,
            &fx.duct,
            &fx.xs,
            &fx.analytic,
            &ProfileTolerances {
                p: 0.05,
                t: 0.05,
                m: 0.05,
                m_skip_above: Some(0.92),
            },
        );
    }

    #[test]
    fn stagnation_temperature_rise_matches_the_applied_heat() {
        let fx = fixture();
        let mdot = fx.res.branches["b0"].mdot;
        let i = 10;
        let node = &fx.res.nodes[format!("n{i}").as_str()];
        let m = node_mach(mdot, node.density, node.temperature, D_PIPE);
        let t0 = node.temperature * (1.0 + ((GAMMA - 1.0) / 2.0) * m * m);
        assert!((t0 - fx.analytic[i].t0).abs() / fx.analytic[i].t0 < 0.02);
    }
}

/* =========== Case 3 — combined friction and heat, constant area =========== */

mod case_3_combined_friction_and_heat {
    use super::*;

    const M1: f64 = 0.45;
    const F: f64 = 0.002;

    fn duct() -> DuctDef {
        let l = 3207.0 * INCH;
        let q_total = 555.0 * BTU; // 555 Btu/s (paper), uniform along the pipe
        pipe_duct(F, q_total / (std::f64::consts::PI * D_PIPE * l), M1)
    }

    fn grid() -> Vec<f64> {
        cosine_grid(3207.0 * INCH, 20)
    }

    #[test]
    fn the_analytic_solution_spans_the_full_pipe_subsonic_throughout_or_choking_only_at_the_exit() {
        let (d, xs) = (duct(), grid());
        assert!(integrate(&d, &xs).len() >= xs.len() - 1);
    }

    struct Fixture {
        duct: DuctDef,
        xs_used: Vec<f64>,
        analytic: Vec<DuctStation>,
        config: Value,
        res: SteadyResult,
    }

    fn fixture() -> Fixture {
        let (d, xs) = (duct(), grid());
        let analytic = integrate(&d, &xs);
        let last = *analytic.last().unwrap();
        let xs_used: Vec<f64> = xs[..analytic.len()].to_vec();
        let mut o = DuctNetworkOptions::new(last.p, last.t);
        o.initial_mdot = Some(analytic_mdot(&d));
        o.relaxation = Some(0.5);
        o.guess = Some((
            analytic.iter().map(|a| a.p).collect(),
            analytic.iter().map(|a| a.t).collect(),
        ));
        let config = build_duct_network(&d, &xs_used, &o);
        let res = solve_duct(&config);
        Fixture {
            duct: d,
            xs_used,
            analytic,
            config,
            res,
        }
    }

    #[test]
    fn mass_flow_matches_the_analytical_value_upwind_scheme_accuracy_central_under_1_percent() {
        // TS measured 2.2 % under the default limited-upwind faces.
        let fx = fixture();
        let want = analytic_mdot(&fx.duct);
        assert!((fx.res.branches["b0"].mdot - want).abs() / want < 0.04);
        let central = solve_duct(&with_scheme_central(&fx.config));
        assert!((central.branches["b0"].mdot - want).abs() / want < 0.01);
    }

    #[test]
    fn static_p_t_and_mach_profiles_match_the_analytical_combined_solution() {
        let fx = fixture();
        compare_profiles(
            &fx.res,
            &fx.duct,
            &fx.xs_used,
            &fx.analytic,
            &ProfileTolerances {
                p: 0.04,
                t: 0.03,
                m: 0.06,
                m_skip_above: Some(0.95),
            },
        );
    }
}

/* ============ Cases 4 & 5 — converging–diverging nozzle ============ */

/// Linear-diameter converging-diverging nozzle (subsonic at M₁ = 0.25 with
/// f = 0.05, throat Mach ≈ 0.6).
const NOZ_DIN: f64 = 8.0 * INCH;
const NOZ_DTH: f64 = 6.0 * INCH;
const NOZ_DEX: f64 = 7.2 * INCH;
const NOZ_XTH: f64 = 12.0 * INCH;
const NOZ_L: f64 = 30.0 * INCH;

fn nozzle_duct(f: f64, q: f64) -> DuctDef {
    let slope_c = (NOZ_DTH - NOZ_DIN) / NOZ_XTH;
    let slope_d = (NOZ_DEX - NOZ_DTH) / (NOZ_L - NOZ_XTH);
    DuctDef {
        d: Box::new(move |x| {
            if x <= NOZ_XTH {
                NOZ_DIN + slope_c * x
            } else {
                NOZ_DTH + slope_d * (x - NOZ_XTH)
            }
        }),
        dd_dx: Box::new(move |x| if x < NOZ_XTH { slope_c } else { slope_d }),
        f,
        q,
        p1: P1,
        t1: t1(),
        m1: 0.25,
    }
}

/// Cosine-clustered per section, throat station shared (~64 nodes).
fn nozzle_grid() -> Vec<f64> {
    let (n_c, n_d) = (26usize, 38usize);
    let mut xs = Vec::new();
    for i in 0..n_c {
        xs.push((NOZ_XTH / 2.0) * (1.0 - (std::f64::consts::PI * i as f64 / n_c as f64).dcos()));
    }
    for i in 0..=n_d {
        xs.push(
            NOZ_XTH
                + ((NOZ_L - NOZ_XTH) / 2.0)
                    * (1.0 - (std::f64::consts::PI * i as f64 / n_d as f64).dcos()),
        );
    }
    xs
}

struct NozzleFixture {
    duct: DuctDef,
    xs: Vec<f64>,
    analytic: Vec<DuctStation>,
    res: SteadyResult,
}

fn nozzle_fixture(q: f64) -> NozzleFixture {
    let duct = nozzle_duct(0.05, q);
    let xs = nozzle_grid();
    let analytic = integrate(&duct, &xs);
    let last = *analytic.last().unwrap();
    let mut o = DuctNetworkOptions::new(last.p, last.t);
    o.guess = Some((
        (0..xs.len()).map(|i| analytic[i].p).collect(),
        (0..xs.len()).map(|i| analytic[i].t).collect(),
    ));
    let res = solve_duct(&build_duct_network(&duct, &xs, &o));
    NozzleFixture {
        duct,
        xs,
        analytic,
        res,
    }
}

mod case_4_nozzle_flow_with_friction_adiabatic {
    use super::*;

    #[test]
    fn the_analytic_nozzle_flow_stays_subsonic() {
        let (duct, xs) = (nozzle_duct(0.05, 0.0), nozzle_grid());
        let analytic = integrate(&duct, &xs);
        assert_eq!(analytic.len(), xs.len());
        let max_m = analytic.iter().map(|a| a.m).fold(0.0, f64::max);
        assert!(max_m < 1.0 && max_m > 0.4, "{max_m}");
    }

    #[test]
    fn mass_flow_matches_the_analytical_value() {
        let fx = nozzle_fixture(0.0);
        let want = analytic_mdot(&fx.duct);
        assert!((fx.res.branches["b0"].mdot - want).abs() / want < 0.02);
    }

    #[test]
    fn static_p_t_and_mach_profiles_match_the_analytical_nozzle_solution() {
        let fx = nozzle_fixture(0.0);
        compare_profiles(
            &fx.res,
            &fx.duct,
            &fx.xs,
            &fx.analytic,
            &ProfileTolerances {
                p: 0.04,
                t: 0.02,
                m: 0.06,
                m_skip_above: None,
            },
        );
    }

    #[test]
    fn mach_peaks_at_the_throat_and_the_flow_decelerates_in_the_diffuser() {
        let fx = nozzle_fixture(0.0);
        let mdot = fx.res.branches["b0"].mdot;
        let mach_at = |i: usize| {
            let node = &fx.res.nodes[format!("n{i}").as_str()];
            node_mach(mdot, node.density, node.temperature, (fx.duct.d)(fx.xs[i]))
        };
        let i_throat = fx
            .xs
            .iter()
            .position(|x| (x - NOZ_XTH).abs() < 1e-12)
            .unwrap();
        assert!(i_throat > 0);
        let (m_in, m_th, m_ex) = (mach_at(1), mach_at(i_throat), mach_at(fx.xs.len() - 2));
        assert!(m_th > m_in);
        assert!(m_th > m_ex);
    }
}

mod case_5_nozzle_flow_with_friction_and_heat {
    use super::*;

    const Q: f64 = 1e6; // W/m² constant wall flux (paper: arbitrary constant q)

    #[test]
    fn the_analytic_heated_nozzle_flow_stays_subsonic() {
        let (duct, xs) = (nozzle_duct(0.05, Q), nozzle_grid());
        let analytic = integrate(&duct, &xs);
        assert_eq!(analytic.len(), xs.len());
        assert!(analytic.iter().map(|a| a.m).fold(0.0, f64::max) < 1.0);
    }

    #[test]
    fn mass_flow_matches_the_analytical_value() {
        let fx = nozzle_fixture(Q);
        let want = analytic_mdot(&fx.duct);
        assert!((fx.res.branches["b0"].mdot - want).abs() / want < 0.02);
    }

    #[test]
    fn static_p_t_and_mach_profiles_match_the_analytical_heated_nozzle_solution() {
        let fx = nozzle_fixture(Q);
        compare_profiles(
            &fx.res,
            &fx.duct,
            &fx.xs,
            &fx.analytic,
            &ProfileTolerances {
                p: 0.04,
                t: 0.03,
                m: 0.06,
                m_skip_above: None,
            },
        );
    }

    #[test]
    fn heating_raises_the_stagnation_temperature_along_the_nozzle() {
        let fx = nozzle_fixture(Q);
        let mdot = fx.res.branches["b0"].mdot;
        let i_ex = fx.xs.len() - 2;
        let node = &fx.res.nodes[format!("n{i_ex}").as_str()];
        let m = node_mach(
            mdot,
            node.density,
            node.temperature,
            (fx.duct.d)(fx.xs[i_ex]),
        );
        let t0 = node.temperature * (1.0 + ((GAMMA - 1.0) / 2.0) * m * m);
        let a = fx.analytic[i_ex];
        assert!(t0 > t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * 0.25 * 0.25));
        assert!((t0 - a.t0).abs() / a.t0 < 0.03);
    }
}

/* ===== Feature-level checks: fixed friction factor, kineticEnergy ===== */

mod pipe_friction_factor_and_settings_kinetic_energy {
    use super::*;

    fn water_net(nodes: Value, branches: Value, settings: Value) -> NetworkConfig {
        cfg(
            json!({ "meta": { "name": "x", "version": 2 }, "settings": settings,
            "fluid": { "model": "incompressible", "preset": "water" }, "nodes": nodes, "branches": branches }),
        )
    }

    #[test]
    fn a_fixed_friction_factor_produces_exactly_f_l_over_d_rho_v2_over_2() {
        let (f, l): (f64, f64) = (0.002, 10.0);
        let config = water_net(
            json!([
                { "id": "a", "type": "boundary", "pressure": 2e5, "temperature": 300 },
                { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ]),
            json!([{ "id": "p", "from": "a", "to": "b",
                "component": { "type": "pipe", "length": l, "diameter": 0.05, "roughness": 0, "frictionFactor": f } }]),
            json!({ "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 }),
        );
        let res = solve_duct_cfg(config);
        // ΔP = f (L/D) ρ v²/2 ⇒ ṁ = ρ v A with v = √(2 ΔP D/(f L ρ)).
        let rho = 998.0;
        let a = area_of(0.05);
        let v = ((2.0 * 1e5 * 0.05) / (f * l * rho)).sqrt();
        assert!((res.branches["p"].mdot - rho * v * a).abs() / (rho * v * a) < 1e-6);
    }

    #[test]
    fn friction_factor_0_gives_a_frictionless_pipe_dp_0_at_equal_elevation() {
        // Frictionless pipe in series with an orifice: the whole ΔP appears
        // across the orifice and the intermediate node sits at inlet pressure.
        let config = water_net(
            json!([
                { "id": "a", "type": "boundary", "pressure": 2e5, "temperature": 300 },
                { "id": "m", "type": "internal", "pressure": 1.5e5, "temperature": 300 },
                { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ]),
            json!([
                { "id": "p", "from": "a", "to": "m", "component": { "type": "pipe", "length": 10, "diameter": 0.05, "roughness": 0, "frictionFactor": 0 } },
                { "id": "o", "from": "m", "to": "b", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }
            ]),
            json!({ "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 }),
        );
        let res = solve_duct_cfg(config);
        assert!((res.nodes["m"].pressure - 2e5).abs() < 50.0);
    }

    #[test]
    fn kinetic_energy_is_accepted_with_real_fluid_coupled_h_system_covers_every_eos() {
        // Physics assertions live in `real_fluid_kinetic_energy.rs`; this pins
        // the validation contract that the old EOS gate is gone.
        let config = cfg(json!({
            "meta": { "name": "ke realfluid", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100, "kineticEnergy": true },
            "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
            "nodes": [
                { "id": "a", "type": "boundary", "pressure": 2e5, "temperature": 300 },
                { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [{ "id": "p", "from": "a", "to": "b", "component": { "type": "pipe", "length": 10, "diameter": 0.05, "roughness": 1e-5 } }]
        }));
        assert_eq!(validate_network(&config), Vec::<String>::new());
    }

    #[test]
    fn with_kinetic_energy_on_an_adiabatic_accelerating_gas_duct_conserves_t0_static_t_drops() {
        // Two segments of the Fanno pipe: enough to see the static temperature
        // fall below the inlet temperature while T0 is conserved.
        let (f, l): (f64, f64) = (0.002, 40.0);
        let duct = pipe_duct(f, 0.0, 0.5);
        let xs = [0.0, l / 2.0, l];
        let analytic = integrate(&duct, &xs);
        let res = solve_duct(&build_duct_network(
            &duct,
            &xs,
            &DuctNetworkOptions::new(analytic[2].p, analytic[2].t),
        ));
        let node = &res.nodes["n1"];
        assert!(node.temperature < t1()); // static T drops
        let mdot = res.branches["b0"].mdot;
        let m = node_mach(mdot, node.density, node.temperature, D_PIPE);
        let t0 = node.temperature * (1.0 + ((GAMMA - 1.0) / 2.0) * m * m);
        let t0_in = t1() * (1.0 + ((GAMMA - 1.0) / 2.0) * 0.25);
        assert!((t0 - t0_in).abs() / t0_in < 0.01);
    }
}
