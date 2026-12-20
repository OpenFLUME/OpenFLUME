//! Two-stream heat exchanger (`heatExchanger` branch).
//!
//! * the ε-NTU closures against the closed forms of Incropera, DeWitt,
//!   Bergman & Lavine, *Fundamentals of Heat and Mass Transfer*, 6th ed.
//!   (2007), Table 11.3, and Mason's (1955) crossflow series, to rounding;
//! * GFSSP Example 5 (the water-water counterflow exchanger of the GFSSP
//!   version 5 manual) solved with the element, against ε-NTU, the published
//!   GFSSP outlets and the hand-built 12-segment example;
//! * a high-NTU exchanger where the hand-built segregated wall model does not
//!   converge and the element does;
//! * the segmented (zone) mode: exact for constant c_p, convergent in N for a
//!   boiling LN₂ stream;
//! * the analytic (dual) Jacobian of the coupled energy rows against finite
//!   differences;
//! * transient, reverse flow, validation.

mod support;

use openflume_core::components::heat_exchanger::{
    EpsNtuRelation, StreamInlet, crossflow_unmixed_effectiveness, effectiveness, exprel_neg,
    lumped_duty,
};
use openflume_core::dual::Dual;
use openflume_core::math::DetMath;
use openflume_core::schema::{HeatExchangerArrangement, NetworkConfig, SteadyResult};
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, last, steady, transient};

// ── closed forms ────────────────────────────────────────────────────────────

/// Incropera et al. (2007) Table 11.3 written as printed, for comparison.
fn textbook(relation: EpsNtuRelation, ntu: f64, cr: f64) -> f64 {
    let e = |x: f64| x.dexp();
    match relation {
        EpsNtuRelation::Counterflow => {
            (1.0 - e(-ntu * (1.0 - cr))) / (1.0 - cr * e(-ntu * (1.0 - cr)))
        }
        EpsNtuRelation::ParallelFlow => (1.0 - e(-ntu * (1.0 + cr))) / (1.0 + cr),
        EpsNtuRelation::CrossflowCmaxMixed => (1.0 / cr) * (1.0 - e(-cr * (1.0 - e(-ntu)))),
        EpsNtuRelation::CrossflowCminMixed => 1.0 - e(-(1.0 / cr) * (1.0 - e(-cr * ntu))),
        EpsNtuRelation::CrossflowUnmixed => mason_forward(ntu, cr),
    }
}

/// Mason's (1955) series summed forward as printed (Mason, Proc. 2nd U.S.
/// National Congress of Applied Mechanics, ASME, 1955, pp. 801–803):
/// ε = 1/(C_r NTU) Σ_n [1 − e^{−NTU} Σ_{m≤n} NTUᵐ/m!][1 − e^{−C_r NTU} Σ_{m≤n} (C_r NTU)ᵐ/m!].
/// Accurate for moderate NTU and C_r NTU (no tails below rounding).
fn mason_forward(ntu: f64, cr: f64) -> f64 {
    let y = cr * ntu;
    let (mut ca, mut cb) = (0.0, 0.0);
    let (mut ta, mut tb) = ((-ntu).dexp(), (-y).dexp());
    let mut sum = 0.0;
    for n in 0..400 {
        ca += ta;
        cb += tb;
        let term = (1.0 - ca) * (1.0 - cb);
        sum += term;
        ta *= ntu / f64::from(n + 1);
        tb *= y / f64::from(n + 1);
        if term.abs() < 1e-300 {
            break;
        }
    }
    sum / y
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

const NTUS: [f64; 9] = [0.01, 0.1, 0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 10.0];
const CRS: [f64; 6] = [0.1, 0.25, 0.5, 0.75, 0.9, 0.95];

/// Where the printed forms are well conditioned (0.1 ≤ C_r ≤ 0.95, no
/// removable singularity), the implementation agrees with them to 1e-13
/// relative.  The printed counterflow form loses digits as C_r → 1 (its
/// numerator and denominator both vanish), which is why the implementation
/// uses the rewritten form.
#[test]
fn effectiveness_matches_incropera_table_11_3_to_1e_13() {
    for relation in [
        EpsNtuRelation::Counterflow,
        EpsNtuRelation::ParallelFlow,
        EpsNtuRelation::CrossflowCmaxMixed,
        EpsNtuRelation::CrossflowCminMixed,
    ] {
        for ntu in NTUS {
            for cr in CRS {
                let got = effectiveness(relation, ntu, cr);
                let want = textbook(relation, ntu, cr);
                assert!(
                    rel(got, want) < 1e-13,
                    "{relation:?} NTU={ntu} Cr={cr}: {got} vs {want}"
                );
            }
        }
    }
}

/// Mason's series: the downward, logarithm-formed summation agrees with the
/// printed forward summation to 1e-12 relative for NTU ≤ 10.
#[test]
fn crossflow_unmixed_matches_mason_series_to_1e_12() {
    for ntu in NTUS {
        for cr in CRS.iter().copied().chain([1.0]) {
            let got = effectiveness(EpsNtuRelation::CrossflowUnmixed, ntu, cr);
            let want = mason_forward(ntu, cr);
            assert!(rel(got, want) < 1e-12, "NTU={ntu} Cr={cr}: {got} vs {want}");
        }
    }
}

/// Limits (Incropera et al. 2007, Table 11.3): every
/// relation tends to 1 − e^{−NTU} as C_r → 0; counterflow at C_r = 1 is
/// NTU/(1 + NTU).  Checked at C_r = 0 exactly and, for continuity, at C_r
/// one ulp-scale step away, to 1e-14 relative.
#[test]
fn effectiveness_limits_hold_without_cancellation() {
    for ntu in NTUS {
        let single = 1.0 - (-ntu).dexp();
        for relation in EpsNtuRelation::ALL {
            for cr in [0.0, 1e-12] {
                let got = effectiveness(relation, ntu, cr);
                let tol = if cr == 0.0 { 1e-14 } else { 1e-11 };
                assert!(
                    rel(got, single) < tol,
                    "{relation:?} NTU={ntu} Cr={cr}: {got} vs {single}"
                );
            }
        }
        let balanced = ntu / (1.0 + ntu);
        for cr in [1.0, 1.0 - 1e-12] {
            let got = effectiveness(EpsNtuRelation::Counterflow, ntu, cr);
            assert!(rel(got, balanced) < 1e-11, "NTU={ntu} Cr={cr}");
        }
    }
    assert_eq!(exprel_neg(0.0), 1.0);
}

/// Above the series cap the crossflow ε is held at its NTU = 10⁴ value.  For
/// C_r ≤ 0.5 that is 1 to 1e-9; at C_r = 1, the slowest approach, it is
/// 0.99436, 1 − ε = 5.6e-3, and ε(5·10³) is 0.99202: the cap holds ε to
/// within 0.6 % of its NTU → ∞ limit of 1.  Any NTU above the cap returns
/// ε(10⁴).
#[test]
fn crossflow_unmixed_series_is_flat_above_the_ntu_cap() {
    for cr in [0.25, 0.5, 1.0] {
        let a = crossflow_unmixed_effectiveness(5.0e3, cr);
        let b = crossflow_unmixed_effectiveness(1.0e4, cr);
        let c = crossflow_unmixed_effectiveness(1.0e6, cr);
        println!("crossflow unmixed Cr={cr}: eps(5e3)={a:.17} eps(1e4)={b:.17} eps(1e6)={c:.17}");
        let limit_gap = if cr < 1.0 { 1e-9 } else { 6e-3 };
        assert!((1.0 - b).abs() < limit_gap, "Cr={cr}: {b}");
        assert!(b >= a - 1e-9, "Cr={cr}: non-decreasing in NTU");
        assert_eq!(b, c, "capped");
        // ε ≤ 1 up to the rounding of ~10⁴ log-formed terms (2e-10 measured
        // at C_r = 0.25).
        assert!(b <= 1.0 + 1e-9, "Cr={cr}: {b}");
    }
}

/// The dual derivatives of every relation in NTU and C_r agree with central
/// differences (step 1e-6 relative) to 1e-7 relative.
#[test]
fn effectiveness_dual_derivatives_match_central_differences() {
    for relation in EpsNtuRelation::ALL {
        for ntu in [0.3, 1.0, 4.0] {
            for cr in [0.2, 0.6, 0.97] {
                let d_ntu = effectiveness(relation, Dual::new(ntu, 1.0), Dual::new(cr, 0.0)).d;
                let d_cr = effectiveness(relation, Dual::new(ntu, 0.0), Dual::new(cr, 1.0)).d;
                let (hn, hc) = (ntu * 1e-6, cr * 1e-6);
                let fd_ntu = (effectiveness(relation, ntu + hn, cr)
                    - effectiveness(relation, ntu - hn, cr))
                    / (2.0 * hn);
                let fd_cr = (effectiveness(relation, ntu, cr + hc)
                    - effectiveness(relation, ntu, cr - hc))
                    / (2.0 * hc);
                assert!(
                    rel(d_ntu, fd_ntu) < 1e-7,
                    "{relation:?} dNTU {d_ntu} {fd_ntu}"
                );
                assert!(
                    (d_cr - fd_cr).abs() < 1e-7 * fd_cr.abs().max(1e-3),
                    "{relation:?} dCr {d_cr} {fd_cr}"
                );
            }
        }
    }
}

fn inlet(t: f64, cp: f64, mdot: f64) -> StreamInlet<f64> {
    StreamInlet {
        p: 2e5,
        h: cp * t,
        t,
        cp,
        mdot,
    }
}

/// Zero flow on either side gives zero duty for any UA, and the duty into
/// each stream is antisymmetric under swapping the streams (the C_min side
/// and the hot side are found from the values, not the roles).
#[test]
fn lumped_duty_is_zero_without_flow_and_symmetric_in_the_streams() {
    let hot = inlet(350.0, 4180.0, 0.3);
    let cold = inlet(290.0, 3600.0, 0.5);
    for arr in HeatExchangerArrangement::ALL {
        let q0 = lumped_duty(arr, false, 1e3, &inlet(350.0, 4180.0, 0.0), &cold).q;
        assert_eq!(q0, 0.0);
        let mirrored = match arr {
            HeatExchangerArrangement::CrossflowThisMixed => {
                HeatExchangerArrangement::CrossflowOtherMixed
            }
            HeatExchangerArrangement::CrossflowOtherMixed => {
                HeatExchangerArrangement::CrossflowThisMixed
            }
            a => a,
        };
        let a = lumped_duty(arr, false, 1e3, &hot, &cold).q;
        let b = lumped_duty(mirrored, false, 1e3, &cold, &hot).q;
        assert!(a < 0.0, "{arr:?}: the hot stream loses heat");
        assert!(rel(-a, b) < 1e-15, "{arr:?}: {a} vs {b}");
    }
}

// ── networks ────────────────────────────────────────────────────────────────

/// Two once-through streams through one exchanger: flow sources set the
/// flows, K-factor resistances return each stream to its outlet boundary.
#[allow(clippy::too_many_arguments)]
fn two_streams(
    fluid: Value,
    hx: Value,
    (th, mh): (f64, f64),
    (tc, mc): (f64, f64),
    p: f64,
    cold_reversed: bool,
) -> Value {
    let node = |id: &str, ty: &str, t: f64, dp: f64| json!({"id": id, "type": ty, "pressure": p - dp, "temperature": t, "volume": 1e-3});
    let fs = |id: &str, a: &str, b: &str, m: f64| json!({"id": id, "from": a, "to": b, "component": {"type": "flowSource", "massFlow": m}});
    let res = |id: &str, a: &str, b: &str| json!({"id": id, "from": a, "to": b, "component": {"type": "resistance", "k": 1.0, "area": 3e-3}});
    let mut hx_comp = hx;
    hx_comp["type"] = json!("heatExchanger");
    hx_comp["otherBranch"] = json!("cx");
    hx_comp["k"] = json!(1.0);
    hx_comp["area"] = json!(3e-3);
    let cold_branch = if cold_reversed {
        res("cx", "c2", "c1")
    } else {
        res("cx", "c1", "c2")
    };
    let mut cfg_v = json!({
        "settings": {"mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9},
        "fluid": fluid,
        "nodes": [
            node("h_in", "boundary", th, 0.0), node("h1", "internal", th, 1e3),
            node("h2", "internal", th, 2e3), node("h_out", "boundary", th, 1e5),
            node("c_in", "boundary", tc, 0.0), node("c1", "internal", tc, 1e3),
            node("c2", "internal", tc, 2e3), node("c_out", "boundary", tc, 1e5),
        ],
        "branches": [
            fs("hs", "h_in", "h1", mh),
            {"id": "hx", "from": "h1", "to": "h2", "component": hx_comp},
            res("hr", "h2", "h_out"),
            fs("cs", "c_in", "c1", mc),
            cold_branch,
            res("cr", "c2", "c_out"),
        ],
    });
    if cold_reversed {
        // The other stream's branch is drawn c2 → c1 and carries negative
        // flow; its outlet node is still c2.
        cfg_v["nodes"][6]["pressure"] = json!(p - 2e3);
    }
    cfg_v
}

fn water() -> Value {
    json!({"model": "incompressible", "preset": "water"})
}

/// GFSSP Example 5 inputs (as in `gfssp_benchmarks.rs`, benchmark C): hot water
/// 0.4014 kg/s at 310.93 K, cold water 2.454 kg/s at 288.71 K, overall
/// UA = 2094 W/K, counterflow.
fn gfssp_ex5(ua: f64) -> NetworkConfig {
    cfg(two_streams(
        water(),
        json!({"arrangement": "counterflow", "ua": ua}),
        (310.93, 0.4014),
        (288.71, 2.454),
        3e5,
        false,
    ))
}

fn outlets(r: &SteadyResult) -> (f64, f64) {
    (r.nodes["h2"].temperature, r.nodes["c2"].temperature)
}

/// The element solves GFSSP Example 5 exactly as ε-NTU predicts (duty from
/// both outlets within 1e-10 relative of ε·C_min·ΔT_in, energy closure below
/// 1e-12), lands within 0.05 K of the published hot outlet (295.67 K) and
/// 0.3 K of the published cold outlet (290.94 K), and within 0.5 K of the
/// hand-built 12-segment wall model (the shipped example), whose own
/// segmentation error puts its hot outlet 0.44 K above the reference.  The published
/// GFSSP cold outlet does not close the energy balance of its own hot
/// outlet at equal c_p (2.454·ΔT_c = 5.5 K·0.4014 vs 15.26 K): the residual
/// 0.27 K is in the reference.
#[test]
fn gfssp_example_5_with_the_element_matches_eps_ntu_and_the_reference() {
    let res = steady(&gfssp_ex5(2094.0));
    assert!(res.converged);
    let (th, tc) = outlets(&res);
    let hx = &res.heat_exchangers.as_ref().unwrap()["hx"];
    let cp = res.nodes["h1"]
        .properties
        .specific_heat
        .unwrap_or(hx.duty / 0.4014 / (310.93 - th));
    let (ch, cc) = (0.4014 * cp, 2.454 * cp);
    let (cmin, cr) = (ch.min(cc), ch.min(cc) / ch.max(cc));
    let ntu = 2094.0 / cmin;
    let eps = textbook(EpsNtuRelation::Counterflow, ntu, cr);
    let q_closed = eps * cmin * (310.93 - 288.71);
    println!(
        "GFSSP Ex.5 element: Th_out={th:.3} K Tc_out={tc:.3} K Q={:.1} W (eps-NTU {q_closed:.1} W)",
        hx.duty
    );
    assert!(rel(ch * (310.93 - th), q_closed) < 1e-10);
    assert!(rel(cc * (tc - 288.71), q_closed) < 1e-10);
    assert!(rel(hx.effectiveness, eps) < 1e-12);
    let closure = res.energy_closure.as_ref().unwrap();
    assert!(closure.global_relative.abs() < 1e-12);
    assert!((th - 295.67).abs() < 0.05, "published hot outlet");
    assert!((tc - 290.94).abs() < 0.3, "published cold outlet");

    // The shipped hand-built model (12 segments, wall nodes, conductors).
    let r = steady(&support::models::example(
        "water-water-counterflow-heat-exchanger",
    ));
    let (th_hand, tc_hand) = (r.nodes["h12"].temperature, r.nodes["c1"].temperature);
    println!("GFSSP Ex.5 hand-built N=12: Th_out={th_hand:.3} K Tc_out={tc_hand:.3} K");
    assert!((th - th_hand).abs() < 0.5 && (tc - tc_hand).abs() < 0.5);
}

/// Hand-built counterflow exchanger of the shipped example's construction
/// (flow-source streams, one wall node per segment, two convection
/// conductors per wall) for `n` segments and overall UA.
fn hand_built(n: usize, ua: f64) -> NetworkConfig {
    let g = 2.0 * ua / n as f64;
    let node = |id: String, ty: &str, t: f64| json!({"id": id, "type": ty, "pressure": 2e5, "temperature": t});
    let fs = |id: String, a: String, b: String, m: f64| json!({"id": id, "from": a, "to": b, "component": {"type": "flowSource", "massFlow": m}});
    let s = |x: &str| x.to_string();
    let mut nodes = vec![
        node(s("h_in"), "boundary", 310.93),
        node(s("h_out"), "boundary", 310.93),
        node(s("c_in"), "boundary", 288.71),
        node(s("c_out"), "boundary", 288.71),
    ];
    let (mut solids, mut conductors, mut branches) = (vec![], vec![], vec![]);
    for i in 1..=n {
        nodes.push(node(format!("h{i}"), "internal", 310.93));
        nodes.push(node(format!("c{i}"), "internal", 288.71));
        solids.push(json!({"id": format!("w{i}"), "type": "solid", "temperature": 300, "mass": 0.1, "cp": 500}));
        conductors.push(json!({"id": format!("hw{i}"), "from": format!("h{i}"), "to": format!("w{i}"), "type": {"kind": "convection", "h": g, "area": 1}}));
        conductors.push(json!({"id": format!("cw{i}"), "from": format!("w{i}"), "to": format!("c{i}"), "type": {"kind": "convection", "h": g, "area": 1}}));
    }
    branches.push(fs(s("hb0"), s("h_in"), s("h1"), 0.4014));
    for i in 1..n {
        branches.push(fs(
            format!("hb{i}"),
            format!("h{i}"),
            format!("h{}", i + 1),
            0.4014,
        ));
    }
    branches.push(fs(format!("hb{n}"), format!("h{n}"), s("h_out"), 0.4014));
    branches.push(fs(s("cb0"), s("c_in"), format!("c{n}"), 2.454));
    for i in (2..=n).rev() {
        branches.push(fs(
            format!("cb{}", n - i + 1),
            format!("c{i}"),
            format!("c{}", i - 1),
            2.454,
        ));
    }
    branches.push(fs(format!("cb{n}"), s("c1"), s("c_out"), 2.454));
    cfg(json!({
        "settings": {"mode": "steady", "tolerance": 1e-8, "maxIterations": 500, "relaxation": 0.9},
        "fluid": water(),
        "nodes": nodes, "solidNodes": solids, "conductors": conductors, "branches": branches,
    }))
}

/// GFSSP Example 5 streams at UA = 6·10⁵ W/K over 3 segments: NTU ≈ 120 per
/// segment.  The hand-built wall model converges through the wall response
/// (#89) and closes its energy balance within the steady closure bound,
/// 1e-4 of the throughput; the element converges to the ε-NTU duty (ε → 1
/// at NTU = 357, C_r = 0.16) with closure below 1e-12.
#[test]
fn high_ntu_exchanger_converges_as_an_element_and_as_a_wall_model() {
    let ua = 6.0e5;
    let hand = steady(&hand_built(3, ua));
    let hand_closure = hand.energy_closure.as_ref().unwrap();
    println!(
        "hand-built N=3 UA={ua}: converged={} closure={:.3e}",
        hand.converged, hand_closure.global_relative
    );
    assert!(hand.converged);
    assert!(hand_closure.global_relative.abs() < 1e-4);

    let res = steady(&gfssp_ex5(ua));
    assert!(res.converged);
    let hx = &res.heat_exchangers.as_ref().unwrap()["hx"];
    let cmin = hx.duty / hx.effectiveness / (310.93 - 288.71);
    let eps = textbook(EpsNtuRelation::Counterflow, ua / cmin, hx.capacity_ratio);
    println!(
        "element UA={ua}: NTU={:.1} eps={:.15}",
        hx.ntu, hx.effectiveness
    );
    assert!(rel(hx.effectiveness, eps) < 1e-12);
    assert!(res.energy_closure.as_ref().unwrap().global_relative.abs() < 1e-12);
    // At ε → 1 the hot stream leaves at the cold inlet temperature.
    assert!((outlets(&res).0 - 288.71).abs() < 1e-9);
    // Counterflow at this NTU: the cold outlet is above the hot outlet.
    assert!(hx.temperature_cross);
    assert!(res.warnings.as_ref().unwrap()[0].contains("temperature cross"));
}

/// Every arrangement solves in the network to its own closed form (duty from
/// the outlets within 1e-10 relative), and reversing the other stream's
/// branch turns counterflow into parallel flow.
#[test]
fn every_arrangement_solves_to_its_closed_form_and_reverse_flow_swaps_counter_and_parallel() {
    let cp: f64 = 4180.0;
    let fluid = json!({"model": "incompressible", "params": {"rho": 1000, "mu": 0.001, "cp": cp}});
    let (th, mh, tc, mc, ua) = (350.0, 0.3, 290.0, 0.5, 1500.0);
    let (ch, cc) = (mh * cp, mc * cp);
    let (cmin, cr) = (ch.min(cc), ch.min(cc) / ch.max(cc));
    for (arr, rev_cold, relation) in [
        ("counterflow", false, EpsNtuRelation::Counterflow),
        ("parallelFlow", false, EpsNtuRelation::ParallelFlow),
        ("crossflowUnmixed", false, EpsNtuRelation::CrossflowUnmixed),
        // This (hot) stream has C_min.
        (
            "crossflowThisMixed",
            false,
            EpsNtuRelation::CrossflowCminMixed,
        ),
        (
            "crossflowOtherMixed",
            false,
            EpsNtuRelation::CrossflowCmaxMixed,
        ),
        ("counterflow", true, EpsNtuRelation::ParallelFlow),
        ("parallelFlow", true, EpsNtuRelation::Counterflow),
    ] {
        let mut v = two_streams(
            fluid.clone(),
            json!({"arrangement": arr, "ua": ua}),
            (th, mh),
            (tc, mc),
            3e5,
            rev_cold,
        );
        if rev_cold {
            // The cold source feeds c1; the reversed branch c2 → c1 carries −ṁ.
            v["branches"][5] = json!({"id": "cr", "from": "c2", "to": "c_out", "component": {"type": "resistance", "k": 1.0, "area": 3e-3}});
        }
        let res = steady(&cfg(v));
        assert!(res.converged, "{arr}");
        if rev_cold {
            assert!(res.branches["cx"].mdot < 0.0);
        }
        let q = ch * (th - res.nodes["h2"].temperature);
        let want = textbook(relation, ua / cmin, cr) * cmin * (th - tc);
        assert!(
            rel(q, want) < 1e-10,
            "{arr} reversed={rev_cold}: {q} vs {want}"
        );
        let hx = &res.heat_exchangers.as_ref().unwrap()["hx"];
        assert!(rel(hx.duty, want) < 1e-10);
    }
}

/// With constant c_p the zone analysis is exact for any zone count (each
/// zone's LMTD is exact), so it reproduces the closed form: counterflow and
/// parallel flow, N = 1 and 7, to 1e-12 relative.
#[test]
fn segmented_mode_reproduces_the_closed_form_for_constant_cp() {
    for (arr, relation) in [
        ("counterflow", EpsNtuRelation::Counterflow),
        ("parallelFlow", EpsNtuRelation::ParallelFlow),
    ] {
        for n in [1, 7] {
            let res = steady(&cfg(two_streams(
                water(),
                json!({"arrangement": arr, "ua": 2094.0, "segments": n}),
                (310.93, 0.4014),
                (288.71, 2.454),
                3e5,
                false,
            )));
            assert!(res.converged);
            let hx = &res.heat_exchangers.as_ref().unwrap()["hx"];
            let lumped = steady(&cfg(two_streams(
                water(),
                json!({"arrangement": arr, "ua": 2094.0}),
                (310.93, 0.4014),
                (288.71, 2.454),
                3e5,
                false,
            )));
            let want = lumped.heat_exchangers.as_ref().unwrap()["hx"].duty;
            let eps = textbook(relation, hx.ntu, hx.capacity_ratio);
            assert!(
                rel(hx.duty, want) < 1e-12,
                "{arr} N={n}: {} vs {want}",
                hx.duty
            );
            assert!(rel(hx.effectiveness, eps) < 1e-12);
        }
    }
}

/// GN₂ at 1 MPa, 300 K, 0.05 kg/s cooled by saturated LN₂ at 0.25 MPa,
/// 0.032 kg/s, counterflow, UA = 150 W/K (the shipped LN₂ precooler).
fn ln2_precooler(segments: Option<u32>) -> NetworkConfig {
    let mut hx = json!({"arrangement": "counterflow", "ua": 150.0});
    if let Some(n) = segments {
        hx["segments"] = json!(n);
    }
    let mut v = two_streams(
        json!({"model": "realFluid", "params": {"fluidName": "Nitrogen"}}),
        hx,
        (300.0, 0.05),
        (90.0, 0.032),
        1e6,
        false,
    );
    for (i, p) in [(4, 2.5e5), (5, 2.49e5), (6, 2.48e5), (7, 2.0e5)] {
        v["nodes"][i]["pressure"] = json!(p);
    }
    v["nodes"][4]["quality"] = json!(0.0);
    // A boundary is set by (P, T) or (P, quality), not both.
    v["nodes"][4].as_object_mut().unwrap().remove("temperature");
    v["nodes"][5]["temperature"] = json!(84.0);
    cfg(v)
}

/// Boiling LN₂ has no finite c_p, so the lumped relation treats it as an
/// isothermal stream (C_r = 0) and misses the superheated vapor leg; the zone
/// analysis follows the real-fluid enthalpy.  The zone duty converges in N
/// (N = 40 and 80 agree to 1e-4 relative), and N = 1 under-predicts it by
/// more than 5 %.  The LN₂ leaves as superheated vapor.
#[test]
fn segmented_mode_converges_in_n_for_a_boiling_ln2_stream() {
    let duty = |n: Option<u32>| {
        let r = steady(&ln2_precooler(n));
        assert!(r.converged, "N={n:?}");
        assert!(r.energy_closure.as_ref().unwrap().global_relative.abs() < 1e-9);
        let hx = r.heat_exchangers.as_ref().unwrap()["hx"].clone();
        (hx, r)
    };
    let (q1, _) = duty(Some(1));
    let (q40, r40) = duty(Some(40));
    let (q80, _) = duty(Some(80));
    let (ql, _) = duty(None);
    println!(
        "LN2 precooler: N=1 {:.1} W, N=40 {:.1} W, N=80 {:.1} W, lumped {:.1} W; gas out {:.2} K, LN2 out {:.2} K, pinch {:.2} K",
        q1.duty,
        q40.duty,
        q80.duty,
        ql.duty,
        q40.this_outlet_temperature,
        q40.other_outlet_temperature,
        q40.approach_temperature.unwrap()
    );
    assert!(rel(q40.duty, q80.duty) < 1e-4);
    assert!(q1.duty < 0.95 * q80.duty);
    assert!(r40.nodes["c2"].quality.is_none(), "superheated vapor");
    assert!(q40.other_outlet_temperature > 150.0);
}

// ── analytic Jacobian ───────────────────────────────────────────────────────

/// Hybrid (dual) Jacobian vs pure finite differences at a non-converged
/// state of the steady coupled system, entry by entry:
/// `|J_dual − J_fd| ≤ 1e-5·max(|J|, row scale)`.  The FD Jacobian is first
/// order with steps of ~1e-7 relative, so its own error sits near 1e-6
/// relative.  Covers the lumped closures (including the crossflow series)
/// with a constant-c_p liquid and the zone analysis with real-fluid
/// nitrogen, where c_p varies along the stream.
#[test]
fn coupled_energy_jacobian_matches_finite_differences() {
    let fluid =
        json!({"model": "incompressible", "params": {"rho": 1000, "mu": 0.001, "cp": 4180}});
    let mut cases: Vec<(String, NetworkConfig)> = Vec::new();
    for arr in HeatExchangerArrangement::ALL {
        cases.push((
            arr.as_str().to_string(),
            cfg(two_streams(
                fluid.clone(),
                json!({"arrangement": arr.as_str(), "ua": 1500.0}),
                (350.0, 0.3),
                (290.0, 0.5),
                3e5,
                false,
            )),
        ));
    }
    cases.push(("LN2 segmented".into(), ln2_precooler(Some(10))));
    for (label, c) in cases {
        let ctx = build_solver_context(&c).unwrap();
        let mut state = create_initial_state(&ctx, &c).unwrap();
        // Off-solution: flows 10 % above the sources, so every row is live.
        state.mdots.iter_mut().for_each(|m| *m *= 1.1);
        let p = probe_jacobians(&ctx, &state, ProbeOptions::default(), None).unwrap();
        let n = p.x.len();
        let mut worst: f64 = 0.0;
        for i in 0..n {
            let row_scale = (0..n)
                .map(|k| p.hybrid[i][k].abs().max(p.fd[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let (a, b) = (p.hybrid[i][k], p.fd[i][k]);
                let err = (a - b).abs() / row_scale.max(1e-300);
                worst = worst.max(err);
                assert!(
                    err < 1e-5,
                    "{label}: J[{i}][{k}] dual {a:e} vs fd {b:e} (row scale {row_scale:e})"
                );
            }
        }
        println!("{label}: worst |J_dual - J_fd| / row scale = {worst:.2e}");
    }
}

// ── transient, validation ───────────────────────────────────────────────────

/// Transient: from cold internal nodes, the exchanger network settles to the
/// steady solution (outlets within 1e-6 K after 60 s with 1 L nodes).
#[test]
fn transient_settles_to_the_steady_solution() {
    let mut v = two_streams(
        water(),
        json!({"arrangement": "counterflow", "ua": 2094.0}),
        (310.93, 0.4014),
        (288.71, 2.454),
        3e5,
        false,
    );
    let st = steady(&cfg(v.clone()));
    v["settings"] = json!({"mode": "transient", "dt": 0.5, "endTime": 60, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 0.9});
    let tr = transient(&cfg(v));
    assert!(tr.converged);
    for id in ["h2", "c2"] {
        let t_end = last(&tr.nodes[id].temperature);
        assert!(
            (t_end - st.nodes[id].temperature).abs() < 1e-6,
            "{id}: {t_end} vs {}",
            st.nodes[id].temperature
        );
    }
}

fn messages(v: Value) -> Vec<String> {
    validate_network(&cfg(v))
}

#[test]
fn validation_rejects_bad_pairings_and_parameters() {
    let base = two_streams(
        water(),
        json!({"arrangement": "crossflowUnmixed", "ua": 100.0}),
        (310.0, 0.4),
        (290.0, 2.0),
        3e5,
        false,
    );
    assert!(
        messages(base.clone()).is_empty(),
        "{:?}",
        messages(base.clone())
    );

    let with = |f: &dyn Fn(&mut Value)| {
        let mut v = base.clone();
        f(&mut v);
        messages(v)
    };
    let has = |m: &[String], s: &str| m.iter().any(|x| x.contains(s));
    let m = with(&|v| v["branches"][1]["component"]["otherBranch"] = json!("nope"));
    assert!(
        has(&m, "Heat exchanger hx otherBranch nope is not a branch"),
        "{m:?}"
    );
    let m = with(&|v| v["branches"][1]["component"]["otherBranch"] = json!("hx"));
    assert!(has(&m, "otherBranch must name a different branch"));
    let m = with(&|v| v["branches"][1]["component"]["segments"] = json!(10));
    assert!(has(&m, "segments requires the counterflow or parallelFlow"));
    let m = with(&|v| {
        v["branches"][1]["component"]["arrangement"] = json!("counterflow");
        v["branches"][1]["component"]["segments"] = json!(0);
    });
    assert!(has(&m, "segments must be an integer in [1, 500]"));
    let m = with(&|v| v["branches"][1]["component"]["ua"] = json!(-1));
    assert!(has(&m, "ua must be a non-negative finite number"));
    let m = with(&|v| v["branches"][1]["to"] = json!("h_out"));
    assert!(has(&m, "outlet node h_out of branch hx is a boundary node"));
}

// ── flow reversal into a boundary, stagnant streams ─────────────────────────

/// Hot water through `hx` (a → b) at 0.5 kg/s; the cold stream `cx` is drawn
/// cin → d from a boundary, and a flow source on d → cout sets its flow
/// `cold_mdot` (negative: the cold stream runs d → cin, into the boundary).
fn boundary_inlet(cold_mdot: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "hin", "type": "boundary", "pressure": 3.0e5, "temperature": 350.0 },
            { "id": "a", "type": "internal", "pressure": 2.5e5, "temperature": 330.0 },
            { "id": "b", "type": "internal", "pressure": 2.0e5, "temperature": 330.0 },
            { "id": "hout", "type": "boundary", "pressure": 1.0e5, "temperature": 330.0 },
            { "id": "cin", "type": "boundary", "pressure": 2.0e5, "temperature": 290.0 },
            { "id": "d", "type": "internal", "pressure": 2.0e5, "temperature": 300.0 },
            { "id": "cout", "type": "boundary", "pressure": 2.0e5, "temperature": 290.0 }
        ],
        "branches": [
            { "id": "h0", "from": "hin", "to": "a", "component": { "type": "flowSource", "massFlow": 0.5 } },
            { "id": "hx", "from": "a", "to": "b", "component": { "type": "heatExchanger",
                "otherBranch": "cx", "arrangement": "counterflow", "ua": 2000.0, "k": 1.0, "area": 0.001 } },
            { "id": "h2", "from": "b", "to": "hout", "component": { "type": "pipe", "length": 1.0, "diameter": 0.03, "roughness": 1.5e-6 } },
            { "id": "cx", "from": "cin", "to": "d", "component": { "type": "pipe", "length": 1.0, "diameter": 0.03, "roughness": 1.5e-6 } },
            { "id": "c2", "from": "d", "to": "cout", "component": { "type": "flowSource", "massFlow": cold_mdot } }
        ]
    })
}

#[test]
fn a_stream_reversed_into_a_boundary_stops_the_solve() {
    // Drawn forward the duty lands in d and the hot side's loss is the cold
    // side's gain: the energy balance closes within its bound (1e-4 of the
    // throughput; ε-NTU itself is checked above).
    let fwd = steady(&cfg(boundary_inlet(0.3)));
    assert!(fwd.converged);
    // Constant c_p: ṁ_c ΔT_c = ṁ_h ΔT_h (1e-9 relative).
    let gained = 0.3 * (fwd.nodes["d"].temperature - 290.0);
    let lost = 0.5 * (350.0 - fwd.nodes["b"].temperature);
    assert!(rel(gained, lost) < 1e-9, "{gained} vs {lost}");
    let c = fwd.energy_closure.as_ref().unwrap();
    assert!(
        c.global_relative < 1e-4 && c.worst_node_relative < 1e-4,
        "{c:?}"
    );
    // Reversed, the cold stream leaves through cin, a boundary: no energy
    // row receives the 43 kW the hot side gives up, so the solve fails and
    // names the stream and the node.
    let err = support::solve::try_steady(&cfg(boundary_inlet(-0.3))).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("stream cx flows into boundary node cin"),
        "{msg}"
    );
    // The same in a transient run.
    let mut v = boundary_inlet(-0.3);
    v["settings"] = json!({ "mode": "transient", "dt": 0.1, "endTime": 0.3, "tolerance": 1e-8, "maxIterations": 200 });
    for n in v["nodes"].as_array_mut().unwrap() {
        if n["type"] == "internal" {
            n["volume"] = json!(1e-3);
        }
    }
    let err = support::solve::try_transient(&cfg(v)).unwrap_err();
    assert!(
        err.to_string().contains("flows into boundary node cin"),
        "{err}"
    );
}

#[test]
fn a_stagnant_stream_carries_no_duty() {
    // Below 1e-12 kg/s the duty is zero; a zero flow source leaves the cold
    // stream at round-off flow, where ε-NTU alone gives ε = 1 at NTU ≈ 1e16.
    let mut v = boundary_inlet(0.0);
    v["branches"][4]["component"]["massFlow"] = json!(0.0);
    let r = steady(&cfg(v));
    assert!(r.converged);
    let hx = &r.heat_exchangers.as_ref().unwrap()["hx"];
    assert_eq!(hx.duty, 0.0);
    assert_eq!(hx.effectiveness, 0.0);
    assert_eq!(hx.this_outlet_temperature, hx.this_inlet_temperature);
    assert_eq!(hx.other_outlet_temperature, hx.other_inlet_temperature);
    // The hot stream passes unchanged (energy: 0 W exchanged, 1e-9 K).
    assert!((r.nodes["b"].temperature - 350.0).abs() < 1e-9);
}

#[test]
fn the_stagnant_cut_off_is_c1() {
    // Weight 0 at ṁ₀ = 1e-12 kg/s, 1 from 2ṁ₀, smoothstep between: value
    // and slope continuous at both ends (to rounding of the dual).
    use openflume_core::components::heat_exchanger::{STAGNANT_MDOT, stagnant_weight};
    use openflume_core::scalar::Scalar;
    let m0 = STAGNANT_MDOT;
    let w = |m: f64| stagnant_weight(Dual::new(m, 1.0));
    assert_eq!(w(m0).unwrap().value(), 0.0);
    assert!(w(2.0 * m0).is_none());
    let lo = w(m0 * (1.0 + 1e-9)).unwrap();
    let hi = w(m0 * (2.0 - 1e-9)).unwrap();
    assert!(lo.value() < 1e-15 && lo.derivative() * m0 < 1e-8);
    assert!((hi.value() - 1.0).abs() < 1e-15 && hi.derivative() * m0 < 1e-8);
    let mid = w(1.5 * m0).unwrap();
    assert!((mid.value() - 0.5).abs() < 1e-15);
    assert!((mid.derivative() * m0 - 1.5).abs() < 1e-12);
}
