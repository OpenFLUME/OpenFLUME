//! Port of `solidThermalTransient.test.ts`: T-dependent solid properties —
//! SOLVER-COUPLING tests.
//!
//!  A. Thermal-subsystem analytic Jacobian vs central FD
//!     (`probe_thermal_subsystem`): enthalpy-form storage, T-dependent
//!     conduction (k(Tm) slope terms), radiation, convection, heatInput,
//!     clamp-region nodes, mixed with a legacy constant-cp/k node.
//!  B. Lumped-mass cooling with constant heat extraction: backward Euler with
//!     the enthalpy form TELESCOPES — m·(H(T_n) − H(T_0)) = −n·Q·dt exactly —
//!     plus a smooth-crossing time against an INDEPENDENT reference march built
//!     on the raw NIST fit (not the sampled table).
//!  C. Newton cooling with cp(T): solver vs the same reference march; the
//!     constant-cp twin against the exact closed-form BE recurrence.
//!  D. Golden constant-cp bit-identity (values captured on the TS pre-feature
//!     code path; 16-ulp bar of `expectGoldenTrace`).

use openflume_core::math::DetMath;

mod support;

use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_core::solid_properties::{
    ResolvedSolidProperty, SolidProperty, get_solid_material_table, nist_ofhc_copper_cp_fit,
    resolve_solid_property,
};
use openflume_core::solver::{
    ThermalOptions, build_solver_context, create_initial_state, probe_thermal_subsystem,
};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

fn ofhc() -> Value {
    json!({ "material": "ofhc-copper" })
}

fn spec(v: &Value) -> openflume_core::schema::SolidPropertySpec {
    serde_json::from_value(v.clone()).unwrap()
}

fn dummy_fluid() -> (Value, Value) {
    (
        json!([
            { "id": "d1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
            { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ]),
        json!([{ "id": "dum", "from": "d1", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }]),
    )
}

fn close(a: f64, b: f64, digits: i32) {
    assert!((a - b).abs() < 0.5 * 10f64.dpowi(-digits), "{a} vs {b}");
}

/// `expectGoldenTrace` of `src/testUtils/golden.ts` (16 ulp relative).
fn expect_golden_trace(actual: &[f64], golden: &[f64]) {
    assert_eq!(actual.len(), golden.len());
    let tol = 16.0 * f64::EPSILON;
    for (a, g) in actual.iter().zip(golden) {
        assert!(
            (a - g).abs() <= g.abs().max(f64::MIN_POSITIVE) * tol,
            "{actual:?} vs {golden:?}"
        );
    }
}

/* ============================ A. Jacobian vs FD ============================ */

mod thermal_subsystem_jacobian_with_t_dependent_cp_k {
    use super::*;

    const PROBE_T: [(&str, f64); 4] = [
        ("sA", 83.37),
        ("sB", 145.71),
        ("sC", 251.13),
        ("sD", 350.99),
    ];
    const PREV_T: [(&str, f64); 4] = [
        ("sA", 95.13),
        ("sB", 140.53),
        ("sC", 240.27),
        ("sD", 320.41),
    ];
    const DT: f64 = 10.0;
    const FD_DELTA: f64 = 2e-3;

    fn config() -> NetworkConfig {
        cfg(json!({
            "meta": { "name": "thermal Jacobian probe", "version": 2 },
            "settings": { "mode": "transient", "dt": 10, "endTime": 10, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "wHot", "type": "boundary", "pressure": 1e5, "temperature": 250 },
                { "id": "w2", "type": "boundary", "pressure": 1e5, "temperature": 250 }
            ],
            "solidNodes": [
                { "id": "sA", "type": "solid", "temperature": 83.37, "mass": 1.5, "cp": ofhc(), "heatInput": 30 },
                { "id": "sB", "type": "solid", "temperature": 145.71, "mass": 2.0, "cp": { "table": [[4, 12], [100, 260], [300, 400]] } },
                { "id": "sC", "type": "solid", "temperature": 251.13, "mass": 0.8, "cp": 385, "heatInput": -500 },
                // Clamp-region node: T > table max (300 K) — cp clamped, slope 0.
                { "id": "sD", "type": "solid", "temperature": 350.99, "mass": 2.5, "cp": ofhc() },
                { "id": "amb", "type": "ambient", "x": 4, "y": 5, "temperature": 77 }
            ],
            "conductors": [
                { "id": "cAB", "from": "sA", "to": "sB", "type": { "kind": "conduction", "k": ofhc(), "area": 0.02, "length": 0.3 } },
                { "id": "cBC", "from": "sB", "to": "sC", "type": { "kind": "conduction", "k": 150, "area": 0.01, "length": 0.2 } },
                // Clamp-region k: Tm = 301.06 > 300 → k clamped, dk/dT = 0.
                { "id": "cCD", "from": "sC", "to": "sD", "type": { "kind": "conduction", "k": ofhc(), "area": 0.005, "length": 0.4 } },
                { "id": "rA", "from": "sA", "to": "amb", "type": { "kind": "radiation", "emissivity": 0.3, "area": 0.04, "viewFactor": 0.7 } },
                { "id": "rD", "from": "sD", "to": "amb", "type": { "kind": "radiation", "emissivity": 0.9, "area": 0.01, "viewFactor": 1 } },
                { "id": "cvB", "from": "wHot", "to": "sB", "type": { "kind": "convection", "h": 120, "area": 0.03 } }
            ],
            "branches": [{ "id": "dum", "from": "wHot", "to": "w2", "component": { "type": "flowSource", "massFlow": 0 } }]
        }))
    }

    #[test]
    fn probe_temperatures_are_at_least_0_02_k_from_every_cp_k_knot() {
        let mut knots: Vec<f64> = Vec::new();
        for p in [SolidProperty::Cp, SolidProperty::K] {
            knots.extend(
                get_solid_material_table("ofhc-copper", p)
                    .unwrap()
                    .iter()
                    .map(|k| k[0]),
            );
        }
        knots.extend([4.0, 100.0, 300.0]); // sB custom table
        let t = |id: &str| PROBE_T.iter().find(|(i, _)| *i == id).unwrap().1;
        let mut probes: Vec<f64> = PROBE_T.iter().map(|p| p.1).collect();
        probes.push((t("sA") + t("sB")) / 2.0);
        probes.push((t("sC") + t("sD")) / 2.0);
        for tp in probes {
            let d = knots
                .iter()
                .map(|k| (k - tp).abs())
                .fold(f64::INFINITY, f64::min);
            assert!(
                d > 0.02,
                "probe temperature {tp} too close to a knot ({d} K)"
            );
        }
    }

    #[test]
    fn analytic_j_matches_central_fd_of_the_residual_entry_by_entry() {
        let config = config();
        let ctx = build_solver_context(&config).unwrap();
        let mut state = create_initial_state(&ctx, &config).unwrap();
        let mut prev = create_initial_state(&ctx, &config).unwrap();
        for (id, v) in PROBE_T {
            state.solid_t[ctx.solid_node_index[id]] = v;
        }
        for (id, v) in PREV_T {
            prev.solid_t[ctx.solid_node_index[id]] = v;
        }
        let opts = || ThermalOptions {
            dt: Some(DT),
            prev_state: Some(&prev),
            t: None,
        };
        let probe = probe_thermal_subsystem(&ctx, &state, opts(), None, None).unwrap();
        let n = ctx.n_solid;
        assert_eq!(probe.ids, ctx.solid_ids);
        // Central FD of f via the t_override path (state never mutated).
        let t0: Vec<f64> = ctx
            .solid_ids
            .iter()
            .map(|id| PROBE_T.iter().find(|(i, _)| i == id).unwrap().1)
            .collect();
        let mut jfd = vec![vec![0.0; n]; n];
        for k in 0..n {
            let (mut tp, mut tm) = (t0.clone(), t0.clone());
            tp[k] += FD_DELTA;
            tm[k] -= FD_DELTA;
            let fp = probe_thermal_subsystem(&ctx, &state, opts(), None, Some(&tp))
                .unwrap()
                .f;
            let fm = probe_thermal_subsystem(&ctx, &state, opts(), None, Some(&tm))
                .unwrap()
                .f;
            for i in 0..n {
                jfd[i][k] = (fp[i] - fm[i]) / (2.0 * FD_DELTA);
            }
        }
        for i in 0..n {
            let row_scale = (0..n)
                .map(|k| probe.j[i][k].abs().max(jfd[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let tol = (1e-9 * row_scale).max(1e-5 * probe.j[i][k].abs().max(jfd[i][k].abs()));
                let m = (probe.j[i][k] - jfd[i][k]).abs() / tol;
                assert!(
                    m < 1.0,
                    "J[{}][{}]: analytic={} fd={} (margin {m})",
                    probe.ids[i],
                    probe.ids[k],
                    probe.j[i][k],
                    jfd[i][k]
                );
            }
        }
        // Legacy constant-cp node keeps its exact legacy diagonal: −m·cp/dt plus
        // the constant conductances of its two links (cBC: k = 150; cCD: k
        // clamped at the 300 K end-knot value, slope 0 in the clamp region).
        let ResolvedSolidProperty::Curve(k_curve) =
            resolve_solid_property(&spec(&ofhc()), SolidProperty::K, "cCD").unwrap()
        else {
            panic!("curve expected");
        };
        let k_at_300 = k_curve.value(300.0);
        let i_c = ctx.solid_ids.iter().position(|id| id == "sC").unwrap();
        let expected_diag = -(0.8 * 385.0) / DT - (150.0 * 0.01) / 0.2 - (k_at_300 * 0.005) / 0.4;
        close(probe.j[i_c][i_c], expected_diag, 6);
    }
}

/* ===================== B. Lumped-mass cooling, enthalpy ==================== */

/// Independent reference: enthalpy from the RAW NIST fit (not the sampled
/// table), integrated by fine trapezoid on a log grid; inverted by bisection.
struct FitEnthalpy {
    grid: Vec<f64>,
    hg: Vec<f64>,
}

const FIT_T0: f64 = 4.0;
const FIT_T1: f64 = 300.0;

impl FitEnthalpy {
    fn new() -> Self {
        const NPTS: usize = 20001;
        let (u0, u1) = (FIT_T0.dln(), FIT_T1.dln());
        let grid: Vec<f64> = (0..NPTS)
            .map(|i| (u0 + ((u1 - u0) * i as f64) / (NPTS - 1) as f64).dexp())
            .collect();
        let mut hg = vec![0.0];
        for i in 1..NPTS {
            hg.push(
                hg[i - 1]
                    + 0.5
                        * (nist_ofhc_copper_cp_fit(grid[i - 1]) + nist_ofhc_copper_cp_fit(grid[i]))
                        * (grid[i] - grid[i - 1]),
            );
        }
        FitEnthalpy { grid, hg }
    }

    fn h(&self, t: f64) -> f64 {
        let n = self.grid.len();
        if t <= FIT_T0 {
            return nist_ofhc_copper_cp_fit(FIT_T0) * (t - FIT_T0);
        }
        if t >= FIT_T1 {
            return self.hg[n - 1] + nist_ofhc_copper_cp_fit(FIT_T1) * (t - FIT_T1);
        }
        let (mut lo, mut hi) = (0usize, n - 1);
        while hi - lo > 1 {
            let m = (lo + hi) >> 1;
            if self.grid[m] <= t {
                lo = m;
            } else {
                hi = m;
            }
        }
        let cp_lo = nist_ofhc_copper_cp_fit(self.grid[lo]);
        let cp_t = cp_lo
            + (nist_ofhc_copper_cp_fit(self.grid[lo + 1]) - cp_lo)
                * ((t - self.grid[lo]) / (self.grid[lo + 1] - self.grid[lo]));
        self.hg[lo] + 0.5 * (cp_lo + cp_t) * (t - self.grid[lo])
    }

    fn hinv(&self, target: f64) -> f64 {
        let (mut lo, mut hi) = (FIT_T0, FIT_T1);
        for _ in 0..80 {
            let m = 0.5 * (lo + hi);
            if self.h(m) < target {
                lo = m;
            } else {
                hi = m;
            }
        }
        0.5 * (lo + hi)
    }
}

fn crossing_time(times: &[f64], trace: &[f64], thr: f64) -> f64 {
    let idx = trace.iter().position(|v| *v < thr).expect("crossing");
    assert!(idx > 0);
    times[idx - 1]
        + ((times[idx] - times[idx - 1]) * (trace[idx - 1] - thr)) / (trace[idx - 1] - trace[idx])
}

fn mass_trace(r: &TransientResult) -> &Vec<f64> {
    &r.solid_nodes.as_ref().unwrap()["mass"].temperature
}

mod lumped_mass_cooling_with_cp_t {
    use super::*;
    const M: f64 = 2.0; // kg
    const Q: f64 = 400.0; // W extraction
    const DT: f64 = 5.0; // s
    const STEPS: usize = 60;

    fn config(cp: Value) -> NetworkConfig {
        let (nodes, branches) = dummy_fluid();
        cfg(json!({
            "meta": { "name": "lumped ofhc", "version": 2 },
            "settings": { "mode": "transient", "dt": DT, "endTime": DT * STEPS as f64, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes, "branches": branches,
            "solidNodes": [{ "id": "mass", "type": "solid", "temperature": 300, "mass": M, "cp": cp, "heatInput": -Q }]
        }))
    }

    #[test]
    fn per_step_enthalpy_telescopes_exactly() {
        let res = transient(&config(ofhc()));
        let ResolvedSolidProperty::Curve(curve) =
            resolve_solid_property(&spec(&ofhc()), SolidProperty::Cp, "mass").unwrap()
        else {
            panic!("curve expected");
        };
        let h0 = curve.integral(300.0);
        let trace = mass_trace(&res);
        assert_eq!(trace.len(), STEPS + 1);
        let mut worst: f64 = 0.0;
        for n in 1..=STEPS {
            let expected = h0 - (n as f64 * Q * DT) / M;
            worst = worst.max((curve.integral(trace[n]) - expected).abs() / expected.abs());
        }
        assert!(worst < 1e-8, "{worst:e}");
    }

    #[test]
    fn crossing_time_matches_the_independent_nist_fit_reference_march() {
        let res = transient(&config(ofhc()));
        let trace = mass_trace(&res);
        let thresh = 200.0;
        let t_solver = crossing_time(&res.times, trace, thresh);
        // Reference: the same BE map T_n = H⁻¹(H(300) − n·Q·dt/m), same interpolation.
        let fit = FitEnthalpy::new();
        let ref_trace: Vec<f64> = (0..=STEPS)
            .map(|n| fit.hinv(fit.h(300.0) - (n as f64 * Q * DT) / M))
            .collect();
        let t_ref = crossing_time(&res.times, &ref_trace, thresh);
        assert!(
            (t_solver - t_ref).abs() / t_ref < 0.005,
            "{t_solver} vs {t_ref}"
        );
    }

    #[test]
    fn constant_cp_twin_telescopes_linearly_legacy_form_and_differs_macroscopically() {
        let res = transient(&config(json!(385)));
        let trace = mass_trace(&res);
        for n in [1, 17, STEPS] {
            close(trace[n], 300.0 - (n as f64 * Q * DT) / (M * 385.0), 8);
        }
        // Feature engaged: the OFHC node ends far COLDER than the constant-385 one.
        let t_ofhc = mass_trace(&transient(&config(ofhc())))[STEPS];
        assert!(trace[STEPS] - t_ofhc > 5.0);
    }
}

/* ===================== C. Newton cooling with cp(T) ======================== */

mod newton_cooling_with_cp_t {
    use super::*;
    const M: f64 = 2.0;
    const HA: f64 = 5.0; // W/K (h = 50, A = 0.1)
    const TINF: f64 = 77.0;
    const DT: f64 = 2.0;
    const STEPS: usize = 200;

    fn make_cfg(cp: Value) -> NetworkConfig {
        cfg(json!({
            "meta": { "name": "newton cooling", "version": 2 },
            "settings": { "mode": "transient", "dt": DT, "endTime": DT * STEPS as f64, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "cold", "type": "boundary", "pressure": 1e5, "temperature": TINF },
                { "id": "d2", "type": "boundary", "pressure": 1e5, "temperature": TINF }
            ],
            "branches": [{ "id": "dum", "from": "cold", "to": "d2", "component": { "type": "flowSource", "massFlow": 0 } }],
            "solidNodes": [{ "id": "mass", "type": "solid", "x": 0, "y": 5, "temperature": 300, "mass": M, "cp": cp }],
            "conductors": [{ "id": "cv", "from": "cold", "to": "mass", "type": { "kind": "convection", "h": 50, "area": 0.1 } }]
        }))
    }

    #[test]
    fn ofhc_cp_solver_matches_the_independent_nist_fit_be_reference_march() {
        let res = transient(&make_cfg(ofhc()));
        assert!(res.converged);
        let trace = mass_trace(&res);
        let t_solver = crossing_time(&res.times, trace, 100.0);
        // Reference march: m·(H_fit(Tn) − H_fit(Tn−1)) = −hA·(Tn − T∞)·dt, bisection per step.
        let fit = FitEnthalpy::new();
        let mut reference = vec![300.0];
        for n in 1..=STEPS {
            let t_prev = reference[n - 1];
            let (mut lo, mut hi) = (TINF, t_prev);
            for _ in 0..80 {
                let mid = 0.5 * (lo + hi);
                let r = M * (fit.h(mid) - fit.h(t_prev)) + HA * (mid - TINF) * DT;
                if r < 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            reference.push(0.5 * (lo + hi));
        }
        let t_ref = crossing_time(&res.times, &reference, 100.0);
        assert!(
            (t_solver - t_ref).abs() / t_ref < 0.005,
            "{t_solver} vs {t_ref}"
        );
    }

    #[test]
    fn constant_cp_solver_matches_the_exact_closed_form_be_recurrence() {
        let res = transient(&make_cfg(json!(385)));
        let trace = mass_trace(&res);
        let a = (HA * DT) / (M * 385.0);
        for n in [1, 37, STEPS] {
            // BE recurrence: Tn = (T_{n−1} + a·T∞)/(1 + a), exact by induction.
            let mut t = 300.0;
            for _ in 0..n {
                t = (t + a * TINF) / (1.0 + a);
            }
            assert!((trace[n] - t).abs() / t < 1e-9, "n={n}");
        }
    }
}

/* ================== D. Golden constant-cp bit-identity ===================== */

mod golden_constant_cp_bit_identity {
    use super::*;

    fn config_json() -> Value {
        json!({
            "meta": { "name": "golden thermal", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.5, "endTime": 5, "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "w1", "type": "boundary", "pressure": 1e5, "temperature": 300 },
                { "id": "w2", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "solidNodes": [
                { "id": "gA", "type": "solid", "temperature": 320, "mass": 1.5, "cp": 385, "heatInput": 25 },
                { "id": "gB", "type": "solid", "temperature": 280, "mass": 0.8, "cp": 200 },
                { "id": "amb", "type": "ambient", "x": 2, "y": 5, "temperature": 77 }
            ],
            "conductors": [
                { "id": "cd", "from": "gA", "to": "gB", "type": { "kind": "conduction", "k": 123.4, "area": 0.02, "length": 0.3 } },
                { "id": "cv", "from": "w1", "to": "gA", "type": { "kind": "convection", "h": 55, "area": 0.05 } },
                { "id": "rd", "from": "gB", "to": "amb", "type": { "kind": "radiation", "emissivity": 0.3, "area": 0.04, "viewFactor": 0.7 } }
            ],
            "branches": [{ "id": "dum", "from": "w1", "to": "w2", "component": { "type": "flowSource", "massFlow": 0 } }]
        })
    }

    #[test]
    fn transient_traces_identical_to_the_pre_feature_solver_all_timesteps() {
        let res = transient(&cfg(config_json()));
        assert!(res.converged);
        let g_a = [
            320.0,
            319.6990034034584,
            319.40757061762343,
            319.12539217017655,
            318.85216860557387,
            318.58761016129154,
            318.33143645450923,
            318.08337617889595,
            317.8431668111741,
            317.6105543271476,
            317.38529292688963,
        ];
        let g_b = [
            280.0,
            280.98602005912846,
            281.9398986029289,
            282.8626760032627,
            283.7553590288973,
            284.6189219275957,
            285.45430747351134,
            286.26242798099554,
            287.04416628589007,
            287.8003766953427,
            288.53188590715104,
        ];
        let cd_heat = [
            329.06666666666666,
            318.47880964602086,
            308.23404844088697,
            298.32127833314445,
            288.72975345079243,
            279.4490752025378,
            270.469181083676,
            261.780333841394,
            253.3731109880034,
            245.23839465098158,
            237.36736174904954,
        ];
        let rd_heat = [
            2.9109331174906226,
            2.9523907249148738,
            2.9929144247457895,
            3.0325102263217296,
            3.0711852477272674,
            3.1089476190487244,
            3.1458063906624165,
            3.1817714464419997,
            3.216853421757848,
            3.251063626130428,
            3.284413970391067,
        ];
        let solids = res.solid_nodes.as_ref().unwrap();
        let conductors = res.conductors.as_ref().unwrap();
        expect_golden_trace(&solids["gA"].temperature, &g_a);
        expect_golden_trace(&solids["gB"].temperature, &g_b);
        expect_golden_trace(&conductors["cd"].heat_rate, &cd_heat);
        expect_golden_trace(&conductors["rd"].heat_rate, &rd_heat);
    }

    #[test]
    fn steady_state_identical_to_the_pre_feature_solver() {
        let mut v = config_json();
        v["settings"] =
            json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 });
        let res = steady(&cfg(v));
        assert!(res.converged);
        let (s, c) = (
            res.solid_nodes.as_ref().unwrap(),
            res.conductors.as_ref().unwrap(),
        );
        assert_eq!(s["gA"].temperature, 307.5575452147347);
        assert_eq!(s["gB"].temperature, 307.04497422695357);
        assert_eq!(c["cd"].heat_rate, 4.216750659479561);
        assert_eq!(c["cv"].heat_rate, -20.78324934052047);
        assert_eq!(c["rd"].heat_rate, 4.216750659479511);
    }
}
