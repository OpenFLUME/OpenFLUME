//! Two-phase injector: Dyer NHNE, SPI and HEM mass flow on the HEOS
//! isentrope.
//!
//! References:
//! * Dyer, Zilliac, Sadhwani, Karabeyoglu & Cantwell, "Modeling Feed System
//!   Flow Physics for Self-Pressurizing Propellants", AIAA 2007-5702,
//!   doi:10.2514/6.2007-5702.
//! * Solomon, "Engineering Model to Calculate Mass Flow Rate of a Two-Phase
//!   Saturated Fluid Through an Injector Orifice", MS report, Utah State
//!   University, 2011 (the weighting correction).
//! * Waxman, "An Investigation of Injectors for Use with High Vapor
//!   Pressure Propellants with Applications to Hybrid Rockets", PhD thesis,
//!   Stanford University, 2014, eq. 2.76 (the Solomon-corrected form).
//! * Waxman, Zimmerman, Cantwell & Zilliac, "Mass Flow Rate and Isolation
//!   Characteristics of Injectors for Use with Self-Pressurizing Oxidizers
//!   in Hybrid Rockets", AIAA 2013-3636 (NTRS 20190001326), Table 1
//!   (injector geometry) and Table 3 (CO₂ test data).

mod support;

use std::sync::Arc;

use openflume_core::components::{Injector, InjectorInlet};
use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::schema::InjectorModel;
use serde_json::json;
use support::solve::{cfg, steady_json, transient_json};

fn fluid(name: &str) -> Arc<dyn FluidModel> {
    Arc::new(RealFluid::new(name).unwrap())
}

/// Compressed liquid at (p, T).
fn liquid_inlet(f: &dyn FluidModel, p: f64, t: f64) -> InjectorInlet {
    let st = f.state_pt(p, t).unwrap();
    InjectorInlet {
        p,
        h: st.h,
        rho: st.rho,
        t,
    }
}

/// Saturated liquid at p.
fn saturated_inlet(f: &dyn FluidModel, p: f64) -> InjectorInlet {
    let s = f.saturation(p).unwrap();
    InjectorInlet {
        p,
        h: s.hf,
        rho: s.rhof,
        t: s.tsat,
    }
}

#[test]
fn spi_is_the_incompressible_orifice_law() {
    // ṁ = C_d A √(2 ρ₁ ΔP), exact (rounding only).
    let n2o = fluid("NitrousOxide");
    let inlet = liquid_inlet(&*n2o, 5.0e6, 280.0);
    let inj = Injector::new(2.0e-6, 0.7, InjectorModel::Spi);
    let m = inj.mass_flow(&inlet, 2.0e6, &*n2o).unwrap();
    let hand = 0.7 * 2.0e-6 * (2.0 * inlet.rho * 3.0e6).sqrt();
    assert!((m / hand - 1.0).abs() < 1e-14, "{m} vs {hand}");
}

#[test]
fn dyer_is_spi_above_the_vapor_pressure() {
    // P₂ ≥ P_v: no vapor forms, κ → ∞, the Dyer flow is the SPI flow.
    let n2o = fluid("NitrousOxide");
    let inlet = liquid_inlet(&*n2o, 6.0e6, 280.0);
    let pv = n2o.saturation_pressure(280.0).unwrap();
    let dyer = Injector::new(1e-6, 0.8, InjectorModel::Dyer);
    let spi = Injector::new(1e-6, 0.8, InjectorModel::Spi);
    let p2 = pv + 1.0e5;
    assert_eq!(
        dyer.mass_flow(&inlet, p2, &*n2o).unwrap(),
        spi.mass_flow(&inlet, p2, &*n2o).unwrap()
    );
}

#[test]
fn hem_matches_a_direct_isentropic_hand_calculation() {
    // G_HEM(P₂) = ρ(P₂, s₁) √(2 (h₁ − h(P₂, s₁))) from a direct HEOS
    // (P, s) flash, at a downstream pressure above the critical one
    // (saturated N₂O at 4 MPa into 3.5 MPa is unchoked), so the critical-flow
    // search returns the end point exactly.
    let n2o = fluid("NitrousOxide");
    let inlet = saturated_inlet(&*n2o, 4.0e6);
    let s1 = n2o.reporting_ph(inlet.p, inlet.h).entropy.unwrap();
    let st = n2o.state_ps(3.5e6, s1).unwrap();
    let hand = st.rho * (2.0 * (inlet.h - st.h)).sqrt();
    let inj = Injector::new(1.0, 1.0, InjectorModel::Hem);
    let g = inj.mass_flux(&inlet, 3.5e6, &*n2o).unwrap();
    assert!((g / hand - 1.0).abs() < 1e-12, "G {g} vs {hand} kg/(m²·s)");
    assert!(st.quality.is_some_and(|q| q > 0.0 && q < 0.2));
}

#[test]
fn critical_flow_holds_the_flux_at_its_maximum() {
    let n2o = fluid("NitrousOxide");
    let inlet = saturated_inlet(&*n2o, 5.0e6);
    for model in [InjectorModel::Hem, InjectorModel::Dyer] {
        let inj = Injector::new(1.0, 1.0, model);
        let g: Vec<f64> = [4.5e6, 3.5e6, 2.5e6, 1.5e6, 1.0e6, 0.5e6]
            .iter()
            .map(|p2| inj.mass_flux(&inlet, *p2, &*n2o).unwrap())
            .collect();
        // Non-decreasing up to the round-off of the maximum search (the
        // search interval starts at P₂): 1e-12 relative.
        for w in g.windows(2) {
            assert!(
                w[1] >= w[0] * (1.0 - 1e-12),
                "{model:?}: flux falls as P₂ drops: {g:?}"
            );
        }
        // Critical: the last two (well below the maximum) are equal.
        assert!((g[5] / g[4] - 1.0).abs() < 1e-9, "{model:?}: {g:?}");
    }
    // Saturated inlet: κ = 1 at every P₂ < P_v, so G_Dyer = (G_SPI +
    // G_HEM)/2 ≥ G_HEM (Waxman 2014, §2.2.2.2: Dyer predicts the higher
    // critical flow).
    let hem = Injector::new(1.0, 1.0, InjectorModel::Hem)
        .mass_flux(&inlet, 1.0e6, &*n2o)
        .unwrap();
    let dyer = Injector::new(1.0, 1.0, InjectorModel::Dyer)
        .mass_flux(&inlet, 1.0e6, &*n2o)
        .unwrap();
    assert!(dyer > hem, "Dyer {dyer} vs HEM {hem}");
}

/// Waxman et al. (2013), Table 3, CO₂ through injector 2 (one straight hole,
/// D = 1.50 mm, L/D = 12.3, square edge).  Average upstream P₁, downstream
/// P₂ and saturation pressure P_s; T₁ = T_sat(P_s).  Test 5 (P₂ > P_s, all
/// liquid) calibrates the discharge coefficient through the SPI law, as
/// Waxman et al. do from single-phase data; Tests 1, 2 and 4 (P₂ < P_s) are
/// predictions.  The published Dyer critical-flow predictions fall within
/// ±15 % of measurement for most tests (Waxman 2014, Fig. 3.23d).
#[test]
fn dyer_against_waxman_2013_co2_table_3() {
    let co2 = fluid("CarbonDioxide");
    let area = std::f64::consts::PI / 4.0 * 1.5e-3 * 1.5e-3;
    let inlet = |p1: f64, ps: f64| {
        let t = co2.saturation_temperature(ps).unwrap();
        liquid_inlet(&*co2, p1, t)
    };
    // Test 5: P₁ 6.48, P₂ 3.83, P_s 2.45 MPa, ṁ 0.089 kg/s.
    let t5 = inlet(6.48e6, 2.45e6);
    let cd = 0.089 / (area * Injector::spi_flux(&t5, 3.83e6));
    let inj = Injector::new(area, cd, InjectorModel::Dyer);
    let cases = [
        ("test 1", 6.78e6, 4.42e6, 5.70e6, 0.059),
        ("test 2", 6.81e6, 5.21e6, 5.63e6, 0.057),
        ("test 3", 6.85e6, 6.15e6, 5.95e6, 0.040),
        ("test 4", 6.89e6, 4.07e6, 5.72e6, 0.060),
    ];
    let mut report = format!("Cd (from test 5) = {cd:.4}\n");
    for (name, p1, p2, ps, measured) in cases {
        let m = inj.mass_flow(&inlet(p1, ps), p2, &*co2).unwrap();
        let err = m / measured - 1.0;
        report += &format!(
            "{name}: model {m:.4} kg/s, measured {measured} kg/s, {:+.1} %\n",
            100.0 * err
        );
        assert!(err.abs() < 0.15, "{report}");
    }
    eprintln!("{report}");
}

/// N₂O through injector 3 (D = 1.50 mm, rounded inlet): Waxman et al.
/// (2013, §III.3) report C_d ≈ 0.77 in the single-phase region and an
/// effective discharge coefficient ṁ/(A √(2 ρ₁ ΔP)) of about 0.6 at
/// ΔP = 2.28 MPa, for P₁ = 4.85 MPa, T₁ = 280 K.
#[test]
fn dyer_effective_cd_against_waxman_2013_n2o() {
    let n2o = fluid("NitrousOxide");
    let area = std::f64::consts::PI / 4.0 * 1.5e-3 * 1.5e-3;
    let inlet = liquid_inlet(&*n2o, 4.85e6, 280.0);
    let p2 = 4.85e6 - 2.28e6;
    let m = Injector::new(area, 0.77, InjectorModel::Dyer)
        .mass_flow(&inlet, p2, &*n2o)
        .unwrap();
    let cd_eff = m / (area * Injector::spi_flux(&inlet, p2));
    eprintln!("N2O effective Cd {cd_eff:.3} (published ≈ 0.6)");
    // "Approximately 0.6", read to one significant figure: ±0.05.
    assert!((cd_eff - 0.6).abs() < 0.05, "Cd_eff {cd_eff}");
}

fn n2o_feed(mode: &str) -> serde_json::Value {
    json!({
        "settings": { "mode": mode, "dt": 0.25, "endTime": 2.0, "tolerance": 1e-7, "maxIterations": 200, "timeStepping": "fixed" },
        "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
        "nodes": [
            { "id": "tank", "type": if mode == "steady" { "boundary" } else { "internal" },
              "pressure": 5.0e6, "temperature": 280.0, "volume": 2.0e-3 },
            { "id": "chamber", "type": "boundary", "pressure": 2.0e6, "temperature": 280.0 }
        ],
        "branches": [
            { "id": "inj", "from": "tank", "to": "chamber", "initialMdot": 0.1,
              "component": { "type": "injector", "area": 4.0e-6, "cd": 0.75 } }
        ]
    })
}

#[test]
fn steady_network_matches_the_closure() {
    let r = steady_json(n2o_feed("steady"));
    assert!(r.converged);
    let n2o = fluid("NitrousOxide");
    let inlet = liquid_inlet(&*n2o, 5.0e6, 280.0);
    let m = Injector::new(4.0e-6, 0.75, InjectorModel::Dyer)
        .mass_flow(&inlet, 2.0e6, &*n2o)
        .unwrap();
    let got = r.branches["inj"].mdot;
    assert!((got / m - 1.0).abs() < 1e-6, "{got} vs {m} kg/s");
}

#[test]
fn transient_drain_lowers_the_flow_with_tank_pressure() {
    let r = transient_json(n2o_feed("transient"));
    assert!(r.converged);
    let m = &r.branches["inj"].mdot;
    let p = &r.nodes["tank"].pressure;
    for k in 2..m.len() {
        assert!(
            p[k] < p[k - 1] && m[k] < m[k - 1],
            "sample {k}: p {p:?} mdot {m:?}"
        );
    }
}

#[test]
fn injector_needs_a_real_fluid() {
    let mut v = n2o_feed("steady");
    v["fluid"] =
        json!({ "model": "incompressible", "params": { "rho": 800.0, "mu": 1e-3, "cp": 2000.0 } });
    let issues = openflume_core::validate::validate_network(&cfg(v));
    assert!(
        issues
            .iter()
            .any(|m| m.contains("Injector inj requires realFluid")),
        "{issues:?}"
    );
}

/// The injector row calls value-only EOS flashes (P–s isentrope, critical
/// search), so the hybrid Jacobian patches it by finite differences, as it
/// does the cavitating venturi.  The patched entries must equal the pure-FD
/// Jacobian's (same code path, same base residual: 1e-9 relative).
#[test]
fn injector_jacobian_row_is_the_finite_difference_patch() {
    use openflume_core::solver::{
        ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
    };
    let mut v = n2o_feed("transient");
    v["nodes"] = json!([
        { "id": "tank", "type": "boundary", "pressure": 5.5e6, "temperature": 280.0 },
        { "id": "manifold", "type": "internal", "pressure": 5.0e6, "temperature": 280.0, "volume": 1.0e-4 },
        { "id": "chamber", "type": "boundary", "pressure": 2.0e6, "temperature": 280.0 }
    ]);
    v["branches"] = json!([
        { "id": "line", "from": "tank", "to": "manifold", "initialMdot": 0.1,
          "component": { "type": "orifice", "area": 1.0e-5, "cd": 0.8 } },
        { "id": "inj", "from": "manifold", "to": "chamber", "initialMdot": 0.1,
          "component": { "type": "injector", "area": 4.0e-6, "cd": 0.75 } }
    ]);
    let config = cfg(v);
    let ctx = build_solver_context(&config).unwrap();
    let state = create_initial_state(&ctx, &config).unwrap();
    let p = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.01),
            t: Some(0.01),
            prev_state: Some(&state),
        },
        None,
    )
    .unwrap();
    let (hybrid, fd) = (p.hybrid.to_rows(), p.fd.to_rows());
    let row = ctx.n_int + 1;
    for k in 0..hybrid[row].len() {
        let (a, b) = (hybrid[row][k], fd[row][k]);
        assert!(
            (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-12),
            "col {k}: {a} vs {b}"
        );
        assert!(a.is_finite());
    }
}
