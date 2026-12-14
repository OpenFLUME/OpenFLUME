//! Port of `src/ui/tests/chilldownFlowModel.test.ts`: flow model of the NBS 9264
//! validation solves (`NBS_LINE_FLOW_MODEL`) — short real-fluid solves.
//!
//!   - the inlet restriction is a K-factor resistance: the solved pressure drop
//!     across it is K ṁ|ṁ| / (2 ρ A²) with ρ between the two end states;
//!   - longitudinal inertia (momentum flux + kinetic energy, GFSSP's formulation,
//!     Cross et al. 2002 Eq. 17) is a real change to the solution and converges;
//!   - the subcooled-LN2 row at 61.74 psia, whose first fluid node stalled
//!     without the restriction, converges over its first minute with it;
//!   - the subcooled-LN2 row at 74.97 psia converges through t = 85 s, where a
//!     node at the dome edge used to stall every tier of the retry cascade.
//!
//! Each solve is N = 3 over the first 60 s (100 s for the last case).

mod support;

use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_validation::chilldown_two_phase::{ChilldownOptions, build_chilldown_two_phase};
use openflume_validation::nbs_chilldown::*;
use openflume_validation::nbs_initial_temperature::initial_wall_temperature_for_point;
use support::solve_transient;

const A: f64 = std::f64::consts::PI / 4.0 * 0.015875 * 0.015875;

fn row_config(id: &str, inertia: bool, restriction: f64, end_time: f64) -> NetworkConfig {
    let p = nbs_chilldown_data().iter().find(|x| x.id == id).unwrap();
    let w = NBS_LINE_WALL_MODEL;
    build_chilldown_two_phase(&ChilldownOptions {
        segments: Some(3),
        length: Some(NBS_CHILLDOWN_RIG.length_m),
        driving_pressure: Some(p.driving_pressure.pa),
        outlet_pressure: Some(101325.0),
        fluid_name: Some(
            if p.fluid == ChilldownFluid::Lh2 {
                "ParaHydrogen"
            } else {
                "Nitrogen"
            }
            .into(),
        ),
        inlet_temperature: p.subcooled_at_temperature.as_ref().map(|t| t.k),
        end_node_layout: Some(w.end_node_layout),
        end_wall_lumping: Some(w.end_wall_lumping),
        wall_material: Some(w.wall_material),
        longitudinal_inertia: Some(inertia),
        inlet_restriction_k: Some(restriction),
        initial_temperature: Some(initial_wall_temperature_for_point(p).k),
        dt: Some(if p.fluid == ChilldownFluid::Lh2 {
            NBS_TIME_STEP_S.lh2
        } else {
            NBS_TIME_STEP_S.ln2
        }),
        end_time: Some(end_time),
        time_stepping: Some("fixed"),
        ..Default::default()
    })
    .unwrap()
}

fn solve(id: &str, inertia: bool, end_time: f64) -> TransientResult {
    solve_transient(&row_config(
        id,
        inertia,
        NBS_LINE_FLOW_MODEL.inlet_restriction_k,
        end_time,
    ))
    .unwrap()
}

#[test]
fn the_inlet_restrictions_pressure_drop_is_k_mdot_abs_mdot_over_2_rho_a_squared() {
    let res = solve("subLN2-P61.74", true, 60.0);
    assert!(res.converged);
    let m = &res.branches["pipe0"].mdot;
    let mut checked = 0;
    for k in 1..m.len() {
        if m[k].is_nan() || m[k] <= 1e-3 {
            continue;
        }
        let dp = res.nodes["f0"].pressure[k] - res.nodes["f1"].pressure[k];
        assert!(dp > 0.0, "step {k}");
        // Implied density of the resistance law lies between the two end states'.
        let rho = NBS_INLET_RESTRICTION_K * m[k] * m[k] / (2.0 * A * A * dp);
        let (r0, r1) = (res.nodes["f0"].density[k], res.nodes["f1"].density[k]);
        assert!(rho > r0.min(r1) * 0.999, "step {k}: {rho} vs {r0} {r1}");
        assert!(rho < r0.max(r1) * 1.001, "step {k}: {rho} vs {r0} {r1}");
        checked += 1;
    }
    assert!(checked > 5, "{checked}");
}

#[test]
fn longitudinal_inertia_changes_the_solution_and_converges() {
    let on = solve("satLN2-P86.73", true, 60.0);
    let off = solve("satLN2-P86.73", false, 60.0);
    assert!(on.converged);
    assert!(off.converged);
    let last = |r: &TransientResult| *r.branches["pipe0"].mdot.last().unwrap();
    // The momentum-flux term is a real pressure drop in the accelerating vapour
    // flow: it lowers the inflow at the same driving pressure.
    assert!(last(&on) < last(&off), "{} vs {}", last(&on), last(&off));
    assert!((last(&on) / last(&off) - 1.0).abs() > 1e-3);
}

#[test]
fn subcooled_ln2_61_74_psia_no_stalled_step_with_the_inlet_restriction() {
    let res = solve("subLN2-P61.74", true, 60.0);
    assert!(res.converged);
    let stalled = res
        .step_residuals_scaled
        .iter()
        .flatten()
        .filter(|&&x| x > 0.01)
        .count();
    assert_eq!(stalled, 0);
}

#[test]
fn subcooled_ln2_74_97_psia_the_dome_edge_step_at_t_85_s_converges() {
    let res = solve("subLN2-P74.97", true, 100.0);
    assert!(res.converged);
    let stalled = res
        .step_residuals_scaled
        .iter()
        .flatten()
        .filter(|&&x| x > 0.01)
        .count();
    assert_eq!(stalled, 0);
}
