//! realMixture nodes in the network solvers: species transport with the
//! mass fractions as Newton unknowns, on the Dalton model of
//! `fluids::real_mixture`.

mod support;

use openflume_core::schema::NetworkConfig;
use openflume_core::solver::{
    ProbeOptions, SolveStepOptions, SolverContext, StepState, build_solver_context,
    create_initial_state, probe_jacobians, solve_state_step,
};
use serde_json::{Value, json};
use support::solve::cfg;

/// Helium from a 3 bar bottle through an orifice into a 10 L tank of
/// nitrogen at 1 bar, 300 K; every fluid on HEOS.
fn he_into_n2(dt: f64, end: f64) -> Value {
    json!({
        "settings": { "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-10, "maxIterations": 200 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": "heos" } },
        "fluids": {
            "he": { "model": "realFluid", "params": { "fluidName": "Helium", "backend": "heos" } },
            "n2": { "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": "heos" } },
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            { "id": "supply", "type": "boundary", "pressure": 3e5, "temperature": 300, "fluid": "he" },
            { "id": "tank", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 0.01,
              "fluid": "gas", "massFractions": { "n2": 1 } }
        ],
        "branches": [
            { "id": "orifice", "from": "supply", "to": "tank", "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } }
        ]
    })
}

/// Advance `steps` fixed steps of `dt` from the initial state.
fn advance(config: &NetworkConfig, dt: f64, steps: usize) -> (SolverContext, StepState) {
    let mut ctx = build_solver_context(config).unwrap();
    let mut state = create_initial_state(&ctx, config).unwrap();
    for k in 1..=steps {
        let prev = state.clone();
        let mut o = SolveStepOptions::new(1e-10, 200, 1.0);
        o.dt = Some(dt);
        o.t = Some(dt * k as f64);
        o.prev_state = Some(&prev);
        let res = solve_state_step(&mut ctx, &mut state, &mut o).unwrap();
        assert!(res.converged(), "step {k} did not converge");
    }
    (ctx, state)
}

#[test]
fn probe_explore() {
    let config = cfg(he_into_n2(0.01, 0.05));
    let (ctx, state) = advance(&config, 0.01, 3);
    let prev = state.clone();
    let p = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.01),
            t: Some(0.04),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = p.x.len();
    println!("x = {:?}", p.x);
    for i in 0..n {
        for k in 0..n {
            println!(
                "J[{i}][{k}] hybrid {:e} fd {:e}",
                p.hybrid[i][k], p.fd[i][k]
            );
        }
    }
}

fn he_into_n2o() -> Value {
    json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.1, "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "NitrousOxide", "backend": "heos" } },
        "fluids": {
            "he": { "model": "realFluid", "params": { "fluidName": "Helium", "backend": "heos" } },
            "n2o": { "model": "realFluid", "params": { "fluidName": "NitrousOxide", "backend": "heos" } },
            "tankMix": { "model": "realMixture", "params": { "components": ["he", "n2o"] } }
        },
        "nodes": [
            { "id": "bottle", "type": "boundary", "pressure": 7e6, "temperature": 293, "fluid": "he" },
            { "id": "tank", "type": "internal", "pressure": 6e6, "temperature": 293, "volume": 0.01,
              "fluid": "tankMix", "massFractions": { "he": 0.002, "n2o": 0.998 } },
            { "id": "dump", "type": "boundary", "pressure": 2e6, "temperature": 293, "fluid": "n2o" }
        ],
        "branches": [
            { "id": "pressurant", "from": "bottle", "to": "tank", "component": { "type": "orifice", "area": 2e-6, "cd": 0.6 } },
            { "id": "outlet", "from": "tank", "to": "dump", "component": { "type": "orifice", "area": 1e-6, "cd": 0.6 } }
        ]
    })
}

#[test]
fn probe_explore_n2o() {
    let config = cfg(he_into_n2o());
    let (ctx, state) = advance(&config, 0.01, 3);
    let prev = state.clone();
    let p = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(0.01),
            t: Some(0.04),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = p.x.len();
    println!("x = {:?}", p.x);
    for i in 0..n {
        for k in 0..n {
            println!(
                "J[{i}][{k}] hybrid {:e} fd {:e}",
                p.hybrid[i][k], p.fd[i][k]
            );
        }
    }
}

#[test]
fn kappa_explore() {
    use openflume_core::fluids::{DaltonMixture, FluidModelExt};
    use std::sync::Arc;
    let mix = Arc::new(DaltonMixture::new(&["Helium", "NitrousOxide"]).unwrap());
    let y = [0.00202, 1.0 - 0.00202];
    let h = 216642.22160528178;
    for p in [6008446.0 - 600.0, 6008446.0, 6008446.0 + 600.0] {
        let st = mix.state_ph(p, h, &y, None, false).unwrap();
        let a = mix.at_composition(&y).unwrap();
        let ss = a.speed_of_sound(p, st.t);
        println!(
            "p {p} rho {} t {} a_ph {:?} a_pt {:?} kappa {:?} comps {:?}",
            st.rho,
            st.t,
            st.sound_speed,
            ss,
            st.sound_speed.map(|a| a * a * st.rho / p),
            st.components
                .iter()
                .map(|c| c.map(|c| (c.phase, c.quality)))
                .collect::<Vec<_>>()
        );
    }
}

fn junction_json(m_he: f64, m_ar: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Argon", "backend": "heos" } },
        "fluids": {
            "he": { "model": "realFluid", "params": { "fluidName": "Helium", "backend": "heos" } },
            "ar": { "model": "realFluid", "params": { "fluidName": "Argon", "backend": "heos" } },
            "mix": { "model": "realMixture", "params": { "components": ["he", "ar"] } }
        },
        "nodes": [
            { "id": "heIn", "type": "boundary", "pressure": 2e5, "temperature": 300, "fluid": "he" },
            { "id": "arIn", "type": "boundary", "pressure": 2e5, "temperature": 400, "fluid": "ar" },
            { "id": "mix", "type": "internal", "pressure": 1.5e5, "temperature": 350, "fluid": "mix",
              "massFractions": { "he": 0.5, "ar": 0.5 } },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300, "fluid": "mix",
              "massFractions": { "he": 0.5, "ar": 0.5 } }
        ],
        "branches": [
            { "id": "fHe", "from": "heIn", "to": "mix", "component": { "type": "flowSource", "massFlow": m_he } },
            { "id": "fAr", "from": "arIn", "to": "mix", "component": { "type": "flowSource", "massFlow": m_ar } },
            { "id": "vent", "from": "mix", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }
        ]
    })
}

#[test]
fn steady_explore() {
    let config = cfg(junction_json(1e-3, 3e-3));
    let mut ctx = build_solver_context(&config).unwrap();
    let mut state = create_initial_state(&ctx, &config).unwrap();
    let p = probe_jacobians(&ctx, &state, ProbeOptions::default(), None).unwrap();
    println!("x = {:?}\nr0 = {:?}", p.x, p.r0);
    let n = p.x.len();
    for i in 0..n {
        println!("hy {:?}", p.hybrid[i].iter().collect::<Vec<_>>());
        println!("fd {:?}", p.fd[i].iter().collect::<Vec<_>>());
    }
    let mut o = SolveStepOptions::new(1e-9, 200, 1.0);
    let res = solve_state_step(&mut ctx, &mut state, &mut o);
    println!("{res:?}");
    println!(
        "{:?} {:?} {:?} {:?}",
        state.node_p, state.node_t, state.mdots, state.node_y
    );
    let p = probe_jacobians(&ctx, &state, ProbeOptions::default(), None).unwrap();
    println!("STUCK x = {:?}\nr0 = {:?}", p.x, p.r0);
    for i in 0..p.x.len() {
        println!("hy {:?}", &p.hybrid[i]);
        println!("fd {:?}", &p.fd[i]);
    }
}
