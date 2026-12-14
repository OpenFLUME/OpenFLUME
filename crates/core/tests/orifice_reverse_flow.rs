//! Port of `orificeReverseFlow.test.ts`.
//!
//! Regression: a compressible orifice (one whose fluid supplies an isentropic
//! exponent, so the solver uses the ṁ − ṁ_expected residual) must carry flow
//! in either direction.  The closure used to pick the upstream/downstream pair
//! by sgn(ṁ); an orifice declared against the pressure gradient then had no
//! root at ṁ < 0 and converged to ṁ ≈ 0.
//!
//! Component level: the momentum-row residual `Orifice::residual_pa` must have
//! its root at `±ṁ_exp` for either declaration, and the dead-end orifice must
//! have its root at zero flow.  The network and transient cases run
//! the solvers (and the live real-fluid backend for the `realFluid` variants).

mod support;

use openflume_core::components::Orifice;

const R: f64 = 287.0;
const GAMMA: f64 = 1.4;
const T: f64 = 300.0;

/// Root of the (monotone-decreasing in ṁ) residual by bisection.
fn root(oc: &Orifice, p_from: f64, p_to: f64, rho_hi: f64) -> f64 {
    let (mut lo, mut hi) = (-10.0, 10.0);
    for _ in 0..300 {
        let mid = 0.5 * (lo + hi);
        if oc.residual_pa(mid, p_from, p_to, rho_hi, Some(GAMMA)) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[test]
fn reversed_declaration_gives_the_equal_and_opposite_flow() {
    let oc = Orifice::new(1e-4, 0.6);
    for (p_hi, p_lo) in [(5e5, 3.5e5), (5e5, 1e5), (2e5, 1.999e5)] {
        let rho = p_hi / (R * T);
        let expected = oc.mass_flow_from_state(p_hi, p_lo, rho, Some(GAMMA));
        let fwd = root(&oc, p_hi, p_lo, rho);
        let rev = root(&oc, p_lo, p_hi, rho);
        assert!(
            (fwd - expected).abs() <= 1e-6 * expected,
            "fwd {fwd} vs {expected}"
        );
        assert!(
            (rev + expected).abs() <= 1e-6 * expected,
            "rev {rev} vs {expected}"
        );
    }
}

#[test]
fn dead_end_gas_orifice_has_zero_flow_at_equal_pressures_either_declaration() {
    let oc = Orifice::new(1e-4, 0.6);
    let rho = 4e5 / (R * T);
    assert_eq!(oc.residual_pa(0.0, 4e5, 4e5, rho, Some(GAMMA)), 0.0);
    assert!(root(&oc, 4e5, 4e5, rho).abs() < 1e-9);
}

mod network {
    use super::support::solve::{cfg, steady, transient};
    use openflume_core::schema::NetworkConfig;
    use serde_json::{Value, json};

    fn cases() -> [(&'static str, Value); 2] {
        [
            (
                "ideal-gas air",
                json!({ "model": "idealGas", "preset": "air" }),
            ),
            (
                "real-fluid nitrogen",
                json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } }),
            ),
        ]
    }

    fn two_reservoirs(fluid: &Value, t: f64, reversed: bool) -> NetworkConfig {
        let (hi, lo) = ("hi", "lo");
        cfg(json!({
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 300, "relaxation": 1 },
            "fluid": fluid,
            "nodes": [
                { "id": hi, "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": t },
                { "id": "mid", "type": "internal", "pressure": 1.5e5, "temperature": t, "volume": 1e-3 },
                { "id": lo, "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": t }
            ],
            "branches": [
                { "id": "o1", "from": if reversed { "mid" } else { hi }, "to": if reversed { hi } else { "mid" },
                  "component": { "type": "orifice", "area": 1e-5, "cd": 0.6 } },
                { "id": "o2", "from": if reversed { lo } else { "mid" }, "to": if reversed { "mid" } else { lo },
                  "component": { "type": "orifice", "area": 1e-5, "cd": 0.6 } }
            ]
        }))
    }

    #[test]
    fn network_reversed_declaration_gives_equal_and_opposite_steady_flow() {
        for (label, fluid) in cases() {
            let fwd = steady(&two_reservoirs(&fluid, 300.0, false));
            let rev = steady(&two_reservoirs(&fluid, 300.0, true));
            assert!(fwd.converged && rev.converged, "{label}");
            let m_fwd = fwd.branches["o1"].mdot;
            assert!(m_fwd > 1e-4, "{label}");
            // Reversed declaration: same magnitude, opposite sign, both branches.
            for id in ["o1", "o2"] {
                assert!(rev.branches[id].mdot < 0.0, "{label}");
                assert!(
                    (rev.branches[id].mdot + fwd.branches[id].mdot).abs() / m_fwd < 1e-6,
                    "{label}"
                );
            }
            assert!(
                (rev.nodes["mid"].pressure - fwd.nodes["mid"].pressure).abs()
                    / fwd.nodes["mid"].pressure
                    < 1e-6,
                "{label}"
            );
        }
    }

    #[test]
    fn network_dead_end_gas_orifice_has_zero_flow_at_equal_pressures() {
        // The ṁ-signed closure used to accept ṁ = 0 at ANY tank pressure
        // below P_out; the steady root is P_tank = P_out with ṁ = 0.
        for reversed in [false, true] {
            let r = steady(&cfg(json!({
                "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 300, "relaxation": 0.9 },
                "fluid": { "model": "idealGas", "preset": "air" },
                "nodes": [
                    { "id": "tank", "type": "internal", "pressure": 1.5e5, "temperature": 300 },
                    { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": 101325, "temperature": 300 }
                ],
                "branches": [{ "id": "o1", "from": if reversed { "out" } else { "tank" }, "to": if reversed { "tank" } else { "out" },
                    "initialMdot": 0, "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
            })));
            assert!(r.converged);
            assert!((r.nodes["tank"].pressure - 101325.0).abs() < 1e-3);
            assert!(r.branches["o1"].mdot.abs() < 1e-9);
        }
    }

    #[test]
    fn network_steady_dead_end_orifice_reaches_equilibrium_from_any_start() {
        // Closed tank behind one orifice from the DEFAULT flow guess: starts
        // cover choked outflow (5e5), unchoked either side (1.5e5, 9e4) and
        // choked inflow (3e4 < r*·P_out), both declarations, both EOS families.
        for (label, fluid) in cases() {
            for reversed in [false, true] {
                for p0 in [5e5, 1.5e5, 9e4, 3e4] {
                    let r = steady(&cfg(json!({
                        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
                        "fluid": fluid,
                        "nodes": [
                            { "id": "tank", "type": "internal", "pressure": p0, "temperature": 300, "volume": 0.1 },
                            { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": 101325, "temperature": 300 }
                        ],
                        "branches": [{ "id": "o1", "from": if reversed { "out" } else { "tank" }, "to": if reversed { "tank" } else { "out" },
                            "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
                    })));
                    let at = format!(
                        "{label}, {}, P0 = {p0}",
                        if reversed { "reversed" } else { "forward" }
                    );
                    assert!(r.converged, "{at}");
                    assert!((r.nodes["tank"].pressure - 101325.0).abs() < 1e-3, "{at}");
                    assert!(r.branches["o1"].mdot.abs() < 1e-9, "{at}");
                    // Stagnant tank: T stays where the start left it (held T, or
                    // held h with a < 1 K Joule–Thomson shift), not 0 K.
                    assert!((r.nodes["tank"].temperature - 300.0).abs() < 2.0, "{at}");
                }
            }
        }
    }

    #[test]
    fn transient_flow_reversal_through_a_gas_orifice_between_two_tanks() {
        // Two closed tanks joined by an orifice, the high-pressure tank at the
        // orifice's `to` end: flow runs to → from (ṁ < 0) and the tanks
        // equalize; the opposite declaration is the exact mirror image.
        let build = |reversed: bool| {
            cfg(json!({
                "settings": { "mode": "transient", "dt": 0.05, "endTime": 3, "tolerance": 1e-9, "maxIterations": 300, "relaxation": 1 },
                "fluid": { "model": "idealGas", "preset": "air" },
                "nodes": [
                    { "id": "a", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 0.01 },
                    { "id": "b", "type": "internal", "pressure": 3e5, "temperature": 300, "volume": 0.01 },
                    { "id": "amb", "type": "boundary", "x": 3, "y": 0, "pressure": 1e5, "temperature": 300 }
                ],
                "branches": [
                    { "id": "o1", "from": if reversed { "b" } else { "a" }, "to": if reversed { "a" } else { "b" },
                      "component": { "type": "orifice", "area": 2e-5, "cd": 0.6 } },
                    { "id": "v1", "from": "a", "to": "amb", "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0 } }
                ]
            }))
        };
        let (fwd, rev) = (transient(&build(false)), transient(&build(true)));
        assert!(fwd.converged && rev.converged);
        let (m_f, m_r) = (&fwd.branches["o1"].mdot, &rev.branches["o1"].mdot);
        // Declared a → b while b is at higher pressure: flow is negative.
        let peak = m_f[1..]
            .iter()
            .map(|m| -m)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(peak > 1e-3);
        for i in 1..m_f.len() {
            assert!(m_f[i] <= 1e-9);
            assert!((m_f[i] + m_r[i]).abs() / peak < 1e-6);
        }
        let last = fwd.times.len() - 1;
        let (pa, pb) = (fwd.nodes["a"].pressure[last], fwd.nodes["b"].pressure[last]);
        assert!((pa - pb).abs() / pb < 0.02);
        assert!(pa > 1.5e5);
    }

    #[test]
    fn transient_sign_change_with_a_scheduled_boundary() {
        // Tank ↔ boundary through one orifice; the boundary is above the tank
        // pressure first (fills), then below it (drains): the flow changes sign
        // and the opposite declaration gives the mirror-image history.
        let build = |reversed: bool| {
            cfg(json!({
                "settings": { "mode": "transient", "dt": 0.05, "endTime": 4, "tolerance": 1e-9, "maxIterations": 300, "relaxation": 1 },
                "fluid": { "model": "idealGas", "preset": "air" },
                "nodes": [
                    { "id": "src", "type": "boundary", "x": 0, "y": 0, "pressure": 3e5, "temperature": 300,
                      "pressureSchedule": [[0, 3e5], [1, 3e5], [1.5, 1e5], [4, 1e5]] },
                    { "id": "tank", "type": "internal", "pressure": 2e5, "temperature": 300, "volume": 0.01 }
                ],
                "branches": [{ "id": "o1", "from": if reversed { "tank" } else { "src" }, "to": if reversed { "src" } else { "tank" },
                    "component": { "type": "orifice", "area": 2e-5, "cd": 0.6 } }]
            }))
        };
        let (fwd, rev) = (transient(&build(false)), transient(&build(true)));
        assert!(fwd.converged && rev.converged);
        let (m_f, m_r) = (&fwd.branches["o1"].mdot, &rev.branches["o1"].mdot);
        let peak = m_f[1..].iter().map(|m| m.abs()).fold(0.0, f64::max);
        assert!(m_f[1..].iter().copied().fold(f64::NEG_INFINITY, f64::max) > 0.1 * peak);
        assert!(m_f[1..].iter().copied().fold(f64::INFINITY, f64::min) < -0.1 * peak);
        for i in 1..m_f.len() {
            assert!((m_f[i] + m_r[i]).abs() / peak < 1e-6);
            let (pf, pr) = (fwd.nodes["tank"].pressure[i], rev.nodes["tank"].pressure[i]);
            assert!((pf - pr).abs() / pf < 1e-6);
        }
    }
}
