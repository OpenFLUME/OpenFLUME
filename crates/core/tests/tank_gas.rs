//! Two-zone tanks with a non-condensable gas (helium) in a `realMixture`
//! ullage over liquid N₂O.
//!
//! The surface law is the stagnant-film evaporation of the vapor through
//! the gas, ṁ″ = (ρD₁₂/δ) ln[(1 − y_∞)/(1 − y_s)], with the surface at
//! T_s = T_sat(P_s) and the gas at P_U − P_s there (module docs of
//! `solver::tanks`).  The checks: a vanishing trace of gas gives the tank
//! of one fluid; every species and the energy close per step; the law
//! holds at the reported surface; the analytic Jacobian matches finite
//! differences.

mod support;

use openflume_core::fluids::{FluidModel, RealFluid};
use openflume_core::math::DetMath;
use openflume_core::schema::{TankTransientResult, TransientResult};
use openflume_core::solver::{
    ProbeOptions, SolverError, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, transient_json, try_transient};

const V_TANK: f64 = 0.005; // m³

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

/// A 5 L spherical N₂O tank at 48 bar, 80 % full of saturated liquid, its
/// ullage superheated to 300 K, drained from the liquid by a flow source
/// of 0.3 kg/s into a 20 bar boundary, h = 100 W/(m²·K) on both sides.
/// The ullage holds N₂O alone.
fn pure_tank(dt: f64, end: f64) -> Value {
    json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-11,
                      "maxIterations": 200, "timeStepping": "fixed" },
        "fluid": heos("NitrousOxide"),
        "nodes": [
            { "id": "liq", "type": "internal", "pressure": 4.8e6, "quality": 0.0,
              "volume": 0.8 * V_TANK },
            { "id": "ull", "type": "internal", "pressure": 4.8e6, "temperature": 300.0,
              "volume": 0.2 * V_TANK },
            { "id": "sink", "type": "boundary", "pressure": 2.0e6, "temperature": 290.0 }
        ],
        "tanks": [
            { "id": "run", "type": "twoZone", "liquid": "liq", "ullage": "ull",
              "geometry": { "shape": "sphere" }, "fillLimits": [0.02, 0.98],
              "interface": { "liquidSide": { "law": "constant", "h": 100.0 },
                             "vaporSide": { "law": "constant", "h": 100.0 } },
              "acceleration": 9.80665 }
        ],
        "branches": [
            { "id": "out", "from": "liq", "to": "sink", "initialMdot": 0.3,
              "component": { "type": "flowSource", "massFlow": 0.3 } }
        ]
    })
}

/// [`pure_tank`] with the ullage a helium–N₂O `realMixture` of helium mass
/// fraction `y_he`, ρD₁₂ = 1.25e-4 kg/(m·s) (1e-6 m²/s at the ullage's
/// 125 kg/m³) and δ = 1 mm.
fn gas_tank(dt: f64, end: f64, y_he: f64) -> Value {
    let mut doc = pure_tank(dt, end);
    doc["fluids"] = json!({
        "he": heos("Helium"),
        "n2o": heos("NitrousOxide"),
        "gas": { "model": "realMixture", "params": { "components": ["he", "n2o"] } }
    });
    doc["nodes"][0]["fluid"] = json!("n2o");
    doc["nodes"][1]["fluid"] = json!("gas");
    doc["nodes"][1]["massFractions"] = json!({ "he": y_he, "n2o": 1.0 - y_he });
    doc["nodes"][2]["fluid"] = json!("n2o");
    doc["tanks"][0]["interface"]["massTransfer"] =
        json!({ "rhoD12": 1.25e-4, "filmThickness": 1e-3 });
    doc
}

/// A 5 L spherical tank, 80 % full of N₂O liquid at 60 bar and 288 K,
/// subcooled under 17 bar of helium and 43 bar of N₂O vapor, drained at
/// `mdot` \[kg/s\]: the helium expands, the ullage cools below the
/// vapor's saturation and N₂O rains out of it.
fn pressurized(dt: f64, end: f64, mdot: f64) -> Value {
    let mut doc = gas_tank(dt, end, 0.0);
    doc["nodes"][0] = json!({ "id": "liq", "type": "internal", "fluid": "n2o",
        "pressure": 6.0e6, "temperature": 288.0, "volume": 0.8 * V_TANK });
    doc["nodes"][1] = json!({ "id": "ull", "type": "internal", "fluid": "gas",
        "partialPressures": { "he": 1.7e6, "n2o": 4.3e6 }, "temperature": 288.0,
        "volume": 0.2 * V_TANK });
    doc["branches"][0]["initialMdot"] = json!(mdot);
    doc["branches"][0]["component"]["massFlow"] = json!(mdot);
    doc
}

fn tank_of<'a>(r: &'a TransientResult, id: &str) -> &'a TankTransientResult {
    &r.tanks.as_ref().expect("tanks result")[id]
}

fn rel(a: f64, b: f64) -> f64 {
    (a / b - 1.0).abs()
}

#[test]
fn the_gas_tank_fixtures_validate() {
    for doc in [gas_tank(0.05, 1.0, 1e-3), pressurized(0.05, 1.0, 0.3)] {
        let issues = validate_network(&cfg(doc));
        assert!(issues.is_empty(), "{issues:?}");
    }
}

/// The ullage with helium mass fraction 0 and 1e-12 against the same tank
/// whose ullage is N₂O alone (2 s at 0.05 s).  Liquid pressure and
/// temperature, ullage pressure and temperature, fill and surface
/// temperature agree to 1e-9 relative, and the exchange flows to 1e-9 of
/// the outflow.  The ullage density is compared after removing its
/// initial-state offset: at the given (P, T) of the first sample the
/// Dalton mixture of N₂O alone and the N₂O fluid give densities 1.1e-9
/// apart (a property of the mixture model, measured here, independent of
/// the tank), and the offset carries along the run.  A fraction of 1e-6
/// moves the states by O(1e-8): the limit is approached linearly.
#[test]
fn a_vanishing_trace_of_helium_gives_the_tank_of_one_fluid() {
    let pure = transient_json(pure_tank(0.05, 2.0));
    assert!(pure.converged);
    let mdot = 0.3;
    for y_he in [0.0, 1e-12] {
        let r = transient_json(gas_tank(0.05, 2.0, y_he));
        assert!(r.converged, "Y_He = {y_he}");
        assert_eq!(r.times, pure.times);
        let (a, b) = (tank_of(&pure, "run"), tank_of(&r, "run"));
        let rho0 = r.nodes["ull"].density[0] / pure.nodes["ull"].density[0];
        for k in 0..r.times.len() {
            for (id, q, x, y) in [
                (
                    "liq",
                    "P",
                    &pure.nodes["liq"].pressure,
                    &r.nodes["liq"].pressure,
                ),
                (
                    "liq",
                    "T",
                    &pure.nodes["liq"].temperature,
                    &r.nodes["liq"].temperature,
                ),
                (
                    "ull",
                    "P",
                    &pure.nodes["ull"].pressure,
                    &r.nodes["ull"].pressure,
                ),
                (
                    "ull",
                    "T",
                    &pure.nodes["ull"].temperature,
                    &r.nodes["ull"].temperature,
                ),
                ("tank", "fill", &a.fill_fraction, &b.fill_fraction),
                (
                    "tank",
                    "T_s",
                    &a.surface_temperature,
                    &b.surface_temperature,
                ),
            ] {
                assert!(
                    rel(y[k], x[k]) < 1e-9,
                    "Y_He {y_he}, {id} {q} sample {k}: {} vs {}",
                    y[k],
                    x[k]
                );
            }
            let rho = r.nodes["ull"].density[k] / pure.nodes["ull"].density[k];
            assert!(rel(rho, rho0) < 1e-9, "Y_He {y_he}, ullage ρ sample {k}");
            for (q, x, y) in [
                ("evaporation", &a.evaporation_rate, &b.evaporation_rate),
                ("separation", &a.separation_rate, &b.separation_rate),
                ("rain-out", &a.rain_out_rate, &b.rain_out_rate),
            ] {
                assert!(
                    (y[k] - x[k]).abs() < 1e-9 * mdot,
                    "Y_He {y_he}, {q} sample {k}: {} vs {}",
                    y[k],
                    x[k]
                );
            }
            let p_s = b.surface_vapor_pressure.as_ref().expect("surface pressure")[k];
            assert!(
                rel(p_s, r.nodes["ull"].pressure[k]) < 1e-9,
                "P_s sample {k}"
            );
        }
        assert!(a.surface_vapor_pressure.is_none());
    }
    // The bias grows with the trace.
    let r = transient_json(gas_tank(0.05, 2.0, 1e-6));
    let worst = (0..r.times.len())
        .map(|k| rel(r.nodes["ull"].pressure[k], pure.nodes["ull"].pressure[k]))
        .fold(0.0, f64::max);
    assert!(worst > 1e-9 && worst < 1e-6, "{worst:e}");
}

/// Tank inventory at sample `k`: liquid N₂O, ullage N₂O and helium
/// \[kg\], and the tank's internal energy \[J\].
fn inventory(r: &TransientResult, k: usize) -> (f64, f64, f64, f64) {
    let zone = |id: &str| {
        let n = &r.nodes[id];
        let m = n.density[k] * n.volume.as_ref().expect("zone volume")[k];
        (m, m * n.properties.internal_energy.as_ref().unwrap()[k])
    };
    let (ml, ul) = zone("liq");
    let (mu, uu) = zone("ull");
    let y_he = r.nodes["ull"].mass_fractions.as_ref().unwrap()["he"][k];
    (ml, mu * (1.0 - y_he), mu * y_he, ul + uu)
}

/// The pressurized tank drained at 0.3 kg/s for 2 s: the helium in the
/// ullage stays at its initial mass, the N₂O of both zones falls at the
/// outflow, and the tank's internal energy falls at ṁ·h_L, each per step
/// to 1e-9 of ṁ (of ṁ·h_fg for the energy), the tolerance the zone and
/// species rows are solved to.  The run crosses rain-out (the ullage
/// cools as the helium expands) and the liquid's flashing.
#[test]
fn every_species_and_the_energy_close_per_step() {
    let (dt, mdot) = (0.05, 0.3);
    let r = transient_json(pressurized(dt, 2.0, mdot));
    assert!(r.converged);
    assert!(r.step_converged.as_ref().unwrap().iter().all(|c| *c));
    let t = tank_of(&r, "run");
    assert!(t.rain_out_rate.iter().any(|m| *m > 0.0), "rain-out");
    assert!(t.separation_rate.iter().any(|m| *m > 0.0), "flashing");
    let f = RealFluid::new("NitrousOxide").unwrap();
    let hl = r.nodes["liq"].properties.enthalpy.as_ref().unwrap();
    let he0 = inventory(&r, 0).2;
    for k in 1..r.times.len() {
        let (ml1, mv1, mh1, u1) = inventory(&r, k);
        let (ml0, mv0, mh0, u0) = inventory(&r, k - 1);
        assert!(((mh1 - mh0) / dt).abs() < 1e-9 * mdot, "helium, sample {k}");
        assert!(rel(mh1, he0) < 1e-9, "helium inventory, sample {k}");
        let n2o = ((ml1 + mv1) - (ml0 + mv0)) / dt + mdot;
        assert!(n2o.abs() < 1e-9 * mdot, "N₂O, sample {k}: {n2o:e}");
        let s = f.saturation(r.nodes["liq"].pressure[k]).unwrap();
        let e = ((u1 - u0) / dt + mdot * hl[k]) / (mdot * (s.hg - s.hf));
        assert!(e.abs() < 1e-9, "energy, sample {k}: {e:e}");
    }
}

/// The surface of every sample of the pressurized run, recomputed from the
/// reported zone states with the N₂O and helium fluids directly (not the
/// mixture model): T_s = T_sat(P_s); the evaporation is the surface heat
/// over h_g − h_f at P_s; and it is the stagnant-film flux
/// A·(ρD₁₂/δ)·ln[(1 − y_∞)/(1 − y_s)], with 1 − y_s the helium share
/// ρ_He(P_U − P_s, T_s)/(ρ_g(P_s) + ρ_He).  The film law is checked to
/// 1e-9 of the flux: the diffusion row is solved to the step's tolerance
/// (1e-11) and the helium density here comes from the helium fluid, not
/// the mixture's component; the agreement measured is 1e-12.  T_s and the
/// heat balance hold to 1e-12, the evaluations they repeat.
#[test]
fn the_surface_obeys_the_stagnant_film_law() {
    let doc = pressurized(0.05, 2.0, 0.3);
    let r = transient_json(doc);
    assert!(r.converged);
    let t = tank_of(&r, "run");
    let n2o = RealFluid::new("NitrousOxide").unwrap();
    let he = RealFluid::new("Helium").unwrap();
    let (rho_d12, delta, h) = (1.25e-4, 1e-3, 100.0);
    let p_s = t.surface_vapor_pressure.as_ref().expect("surface pressure");
    for k in 0..r.times.len() {
        let (u, l) = (&r.nodes["ull"], &r.nodes["liq"]);
        let s = n2o.saturation(p_s[k]).unwrap();
        let t_s = t.surface_temperature[k];
        assert!(rel(t_s, s.tsat) < 1e-12, "T_s sample {k}");
        let area = t.interface_area[k];
        let heat = h * area * (u.temperature[k] - t_s) + h * area * (l.temperature[k] - t_s);
        let evap = t.evaporation_rate[k];
        assert!(
            (evap - heat / (s.hg - s.hf)).abs() <= 1e-12 * evap.abs().max(1e-6),
            "heat balance sample {k}"
        );
        let rho_he = he.state_pt(u.pressure[k] - p_s[k], t_s).unwrap().rho;
        let gas_s = rho_he / (s.rhog + rho_he);
        let gas_bulk = u.mass_fractions.as_ref().unwrap()["he"][k];
        let film = area * rho_d12 / delta * (gas_bulk / gas_s).dln();
        assert!(
            (evap - film).abs() < 1e-9 * film.abs(),
            "film law sample {k}: {evap:e} vs {film:e}"
        );
    }
}

/// The liquid reaches its lower fill limit: the outlet would take helium
/// into a line of one fluid, and the solve stops with that error.
#[test]
fn a_tank_with_a_gas_stops_where_the_outlet_would_ingest_it() {
    let mut doc = pressurized(0.05, 4.0, 0.3);
    doc["nodes"][0]["volume"] = json!(0.1 * V_TANK);
    doc["nodes"][1]["volume"] = json!(0.9 * V_TANK);
    doc["tanks"][0]["fillLimits"] = json!([0.05, 0.98]);
    match try_transient(&cfg(doc)) {
        Err(SolverError::TankIngestsMixture { tank, gas, mdot }) => {
            assert_eq!(tank.as_str(), "run");
            assert_eq!(gas, "he");
            assert!(mdot > 0.0);
        }
        other => panic!("expected TankIngestsMixture, got {other:?}"),
    }
}

/// Analytic (dual) Jacobian against central/forward finite differences at
/// an iterate off the solution: zone pressures apart, separation, rain-out
/// and gas ingestion nonzero (the ingested gas leaves both species of the
/// ullage), and the surface gas pressure off its root.  Tolerance as
/// `tanks.rs`: 1e-5 relative with a floor of 1e-8 of the row's largest
/// entry.  The ullage's h and Y_He columns take 1e-4, as in
/// `real_mixture_network.rs`: their one-sided steps (1e-6 on Y_He = 0.022,
/// 4.4e-5 of it) leave a truncation of that order in the strongly
/// nonlinear ρ(Y) of a helium mixture.  The surface gas-pressure column
/// (before the interface's) and its diffusion row carry nonzero entries.
#[test]
fn gas_tank_jacobian_matches_finite_differences() {
    let config = cfg(pressurized(0.05, 0.05, 0.3));
    let ctx = build_solver_context(&config).unwrap();
    let prev = create_initial_state(&ctx, &config).unwrap();
    let mut state = prev.clone();
    state.node_p[0] = 5.99e6;
    state.node_p[1] = 5.995e6;
    state.iface_x[0] = -1e-5;
    state.tank_flows[0] = [0.01, 0.002, 0.1];
    state.tank_surface_gas_p[0] *= 1.01;
    let probe = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.05),
            t: Some(0.05),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = probe.x.len();
    // [P_L, P_U, ṁ, h_L, h_U, Y_He, ṁ_b, ṁ_r, ṁ_g, P_g,s, x]
    assert_eq!(n, 11);
    let cs = n - 2;
    assert_eq!(probe.x[cs], state.tank_surface_gas_p[0]);
    let mut surface_entries = 0;
    for i in 0..n {
        let row_max = (0..n).map(|k| probe.fd[i][k].abs()).fold(0.0, f64::max);
        for k in 0..n {
            let (a, f) = (probe.hybrid[i][k], probe.fd[i][k]);
            let rel = if k == 4 || k == 5 { 1e-4 } else { 1e-5 };
            let tol = (rel * a.abs().max(f.abs())).max(1e-8 * row_max);
            assert!(
                (a - f).abs() <= tol,
                "J[{i}][{k}] analytic {a:e} vs FD {f:e}"
            );
            if (i == cs || k == cs) && a != 0.0 {
                surface_entries += 1;
            }
        }
    }
    assert!(surface_entries >= 4, "{surface_entries}");
}

fn issues(v: Value) -> Vec<String> {
    validate_network(&cfg(v))
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn has(issues: &[String], text: &str) -> bool {
    issues.iter().any(|i| i.contains(text))
}

#[test]
fn gas_tank_validation_names_each_problem() {
    let mut doc = gas_tank(0.05, 1.0, 1e-3);
    doc["tanks"][0]["interface"]
        .as_object_mut()
        .unwrap()
        .remove("massTransfer");
    assert!(has(&issues(doc), "needs interface.massTransfer"));

    let mut doc = pure_tank(0.05, 1.0);
    doc["tanks"][0]["interface"]["massTransfer"] =
        json!({ "rhoD12": 1.25e-4, "filmThickness": 1e-3 });
    assert!(has(&issues(doc), "applies to a realMixture ullage only"));

    let mut doc = gas_tank(0.05, 1.0, 1e-3);
    doc["tanks"][0]["interface"]["massTransfer"]["filmThickness"] = json!(0.0);
    assert!(has(&issues(doc), "interface.massTransfer.filmThickness"));

    let mut doc = gas_tank(0.05, 1.0, 1e-3);
    doc["fluids"]["co2"] = heos("CarbonDioxide");
    doc["fluids"]["gas"]["params"]["components"] = json!(["co2", "n2o"]);
    doc["nodes"][1]["massFractions"] = json!({ "co2": 1e-3, "n2o": 1.0 - 1e-3 });
    assert!(has(
        &issues(doc),
        "condenses above the liquid's triple point"
    ));

    let mut doc = gas_tank(0.05, 1.0, 1e-3);
    doc["fluids"]["n2"] = heos("Nitrogen");
    doc["fluids"]["gas"]["params"]["components"] = json!(["he", "n2"]);
    doc["nodes"][1]["massFractions"] = json!({ "he": 0.5, "n2": 0.5 });
    assert!(has(&issues(doc), "must list the liquid's fluid \"n2o\""));

    let mut doc = gas_tank(0.05, 1.0, 1e-3);
    doc["fluids"]["ar"] = heos("Argon");
    doc["fluids"]["gas"]["params"]["components"] = json!(["he", "ar", "n2o"]);
    doc["nodes"][1]["massFractions"] = json!({ "he": 1e-3, "ar": 1e-3, "n2o": 0.998 });
    assert!(has(&issues(doc), "must have two components"));
}
