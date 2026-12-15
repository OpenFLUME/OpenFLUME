//! Reacting flow (transient only) — port of
//! `src/core/__tests__/reactingFlow.test.ts`.
//!
//! The TypeScript cases drive `solveTransient` on a well-mixed tank
//! (`solver_level_cases`).  The chemistry model they exercise —
//! `chemistry::make_chemistry_rhs` integrated by the production BDF1 stepper
//! over the same tank conditions — is also checked directly: exponential
//! decay of Y_A and the heat-release temperature rise, with the same
//! tolerances.

use openflume_core::math::DetMath;

mod support;

use indexmap::IndexMap;
use openflume_core::chemistry::{
    ArrheniusReaction, compute_chemistry_rates, compute_chemistry_rates_default, make_chemistry_rhs,
};
use openflume_core::constants::R_UNIVERSAL;
use openflume_core::stiff_ode::{Bdf1Options, StiffOdeError, integrate_bdf1};

fn ab_reaction(k: f64, heat: Option<f64>) -> ArrheniusReaction {
    ArrheniusReaction {
        reactants: [("A".to_string(), 1.0)].into_iter().collect(),
        products: [("B".to_string(), 1.0)].into_iter().collect(),
        a: k,
        b: 0.0,
        ea: 0.0,
        heat_of_reaction: heat,
    }
}

fn names() -> Vec<String> {
    vec!["A".to_string(), "B".to_string()]
}

/// Tank mixture R from the TS fixture: air preset gas constant.
const R_AIR: f64 = 287.0;

mod model_level_chemistry {
    use super::*;

    #[test]
    fn well_mixed_reactor_a_to_b_at_fixed_t_y_a_t_equals_y_a0_exp_minus_k_t_within_1_percent() {
        // k = 10 s⁻¹ (Arrhenius A=10, b=0, Ea=0); no heat of reaction ⇒ T fixed.
        let (t0, p, k, end_time) = (300.0, 2e5, 10.0, 0.5);
        let reactions = [ab_reaction(k, None)];
        let names = names();
        let rhs = make_chemistry_rhs(p, &reactions, &names, R_AIR, 1000.0);
        let out =
            integrate_bdf1(&rhs, &[1.0, 0.0, t0], 0.0, end_time, Bdf1Options::default()).unwrap();
        let expected = (-k * end_time).dexp();
        assert!((out.y[0] - expected).abs() / expected < 0.01);
        // mass is conserved by A → B, T is untouched
        assert!((out.y[0] + out.y[1] - 1.0).abs() < 1e-9);
        assert_eq!(out.y[2], t0);
    }

    #[test]
    fn heat_release_variant_d_t_at_completion_matches_y_a0_dh_rxn_over_cp_within_2_percent() {
        let (t0, p, k, end_time) = (300.0, 2e5, 10.0, 0.5);
        let (dh, cp) = (1e5, 1000.0); // J/kg, J/kg/K
        let reactions = [ab_reaction(k, Some(dh))];
        let names = names();
        let rhs = make_chemistry_rhs(p, &reactions, &names, R_AIR, cp);
        let out =
            integrate_bdf1(&rhs, &[1.0, 0.0, t0], 0.0, end_time, Bdf1Options::default()).unwrap();
        let expected_d_t = dh / cp; // Y_A0 = 1.0
        // The pure model integrates the reaction ODE to t = 0.5 s = 5 reaction
        // times, so 1 − exp(−5) of the heat is released.
        let full = expected_d_t * (1.0 - (-k * end_time).dexp());
        assert!(((out.y[2] - t0) - full).abs() / expected_d_t < 0.02);
        assert!((out.y[2] - (t0 + expected_d_t)).abs() / expected_d_t < 0.02);
    }

    #[test]
    fn rate_law_matches_the_hand_computed_arrhenius_expression() {
        // ω_A = −ν·k·Y_A^n·ρ with k = A·T^b·exp(−Ea/(R·T)), ρ = P/(R·T).
        let reactions = [ArrheniusReaction {
            reactants: [("A".to_string(), 2.0)].into_iter().collect(),
            products: [("B".to_string(), 1.0)].into_iter().collect(),
            a: 3.5e4,
            b: 0.5,
            ea: 5e4,
            heat_of_reaction: Some(2e6),
        }];
        let names = names();
        let y: IndexMap<String, f64> = [("A".to_string(), 0.6), ("B".to_string(), 0.4)]
            .into_iter()
            .collect();
        let (t, p, r, cp) = (900.0, 3e5, 290.0, 1100.0);
        let rates = compute_chemistry_rates(&y, t, p, &reactions, &names, r, cp, R_UNIVERSAL);
        let rho = p / (r * t);
        let k = 3.5e4 * t.dpowf(0.5) * (-5e4 / (R_UNIVERSAL * t)).dexp();
        let rate = k * 0.6_f64.dpowf(2.0);
        let w_a = (0.0 - 2.0) * rate * rho;
        let w_b = (1.0 - 0.0) * rate * rho;
        assert!((rates.omega["A"] / w_a - 1.0).abs() < 1e-14);
        assert!((rates.omega["B"] / w_b - 1.0).abs() < 1e-14);
        // dT/dt = ΔH·(−ω_firstReactant)/(ρ·cp)
        let d_t = 2e6 * (-w_a) / (rho * cp);
        assert!((rates.d_t_dt / d_t - 1.0).abs() < 1e-14);
        assert_eq!(
            compute_chemistry_rates_default(&y, t, p, &reactions, &names, r, cp),
            rates
        );
        // species not in the mixture state count as zero concentration ⇒ no rate
        let none =
            compute_chemistry_rates_default(&IndexMap::new(), t, p, &reactions, &names, r, cp);
        assert_eq!(none.omega["A"], 0.0);
        assert_eq!(none.d_t_dt, 0.0);
    }

    #[test]
    fn heat_of_reaction_without_a_known_first_reactant_gives_nan_like_typescript() {
        let mut rx = ab_reaction(10.0, Some(1e5));
        rx.reactants = [("X".to_string(), 1.0)].into_iter().collect();
        let y: IndexMap<String, f64> = [("A".to_string(), 1.0)].into_iter().collect();
        let r = compute_chemistry_rates_default(&y, 300.0, 2e5, &[rx], &names(), R_AIR, 1000.0);
        assert!(r.d_t_dt.is_nan());
    }

    #[test]
    fn rhs_clamps_negative_mass_fractions_to_zero() {
        let reactions = [ab_reaction(10.0, None)];
        let names = names();
        let rhs = make_chemistry_rhs(2e5, &reactions, &names, R_AIR, 1000.0);
        let dy = rhs(0.0, &[-0.2, 0.5, 300.0]);
        assert_eq!(dy, vec![0.0, 0.0, 0.0]); // zero (not −0) is not required, values equal 0
    }
}

mod chemistry_sub_step_failure_model_level {
    use super::*;

    #[test]
    fn a_failed_stiff_integration_surfaces_as_an_error_not_a_value() {
        // chemistrySubStepFailure.test.ts forces integrateBDF1 to throw
        // ("BDF1 exceeded maxSteps"); the solver must withdraw the step's
        // certification. At model level: the same BDF1 call on the reaction RHS
        // with a tiny step budget returns Err(MaxSteps), never a silent result.
        let reactions = [ab_reaction(1e4, None)];
        let names = names();
        let rhs = make_chemistry_rhs(1e5, &reactions, &names, R_AIR, 1000.0);
        let opts = Bdf1Options {
            max_steps: Some(2),
            ..Bdf1Options::default()
        };
        let err = integrate_bdf1(&rhs, &[1.0, 0.0, 300.0], 0.0, 1.0, opts).unwrap_err();
        assert!(matches!(err, StiffOdeError::MaxSteps { max_steps: 2, .. }));
    }
}

mod solver_level_cases {
    use openflume_core::js_compat::js_round;
    use openflume_core::math::DetMath;
    use serde_json::{Value, json};

    use super::support::solve::transient_json;

    fn tank(k: f64, cp: f64, heat: Option<f64>) -> Value {
        let mut rxn =
            json!({ "reactants": { "A": 1 }, "products": { "B": 1 }, "A": k, "b": 0, "Ea": 0 });
        if let Some(h) = heat {
            rxn["heatOfReaction"] = json!(h);
        }
        let node = |id: &str, kind: &str| {
            let mut n = json!({ "id": id, "type": kind, "pressure": 2e5, "temperature": 300, "massFractions": { "A": 1, "B": 0 } });
            if kind == "internal" {
                n["volume"] = json!(0.001);
            }
            n
        };
        json!({
            "settings": { "mode": "transient", "dt": 0.002, "endTime": 0.5, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": { "model": "idealGas", "preset": "air" },
            "species": { "names": ["A", "B"], "molecularWeights": [0.028, 0.028], "cp": [cp, cp], "reactions": [rxn] },
            "nodes": [node("in", "boundary"), node("tank", "internal"), node("out", "boundary")],
            "branches": [
                { "id": "s1", "from": "in", "to": "tank", "component": { "type": "flowSource", "massFlow": 0 } },
                { "id": "s2", "from": "tank", "to": "out", "component": { "type": "flowSource", "massFlow": 0 } }
            ]
        })
    }

    #[test]
    fn well_mixed_reactor_a_to_b_transient_network_solve() {
        let res = transient_json(tank(10.0, 1000.0, None));
        let idx = js_round(0.5 / 0.002) as usize;
        let ya = res.nodes["tank"].mass_fractions.as_ref().unwrap()["A"][idx];
        let expected = (-10.0_f64 * 0.5).dexp();
        assert!((ya - expected).abs() / expected < 0.01);
    }

    #[test]
    fn heat_release_variant_transient_network_solve() {
        let res = transient_json(tank(10.0, 1000.0, Some(1e5)));
        let idx = js_round(0.5 / 0.002) as usize;
        let tf = res.nodes["tank"].temperature[idx];
        let expected_dt = 1e5 / 1000.0;
        assert!((tf - (300.0 + expected_dt)).abs() / expected_dt < 0.02);
    }
}
