//! Port of `capillaryChannel.test.ts` — the component-level parts
//! (Young–Laplace / Cho et al. thresholds, the per-state pressure drop and
//! its dual twin, snapshot/restore).  The dynamic cases (Washburn filling,
//! Jurin rise, T-junction splitting, pinning/valves/air traps, adaptive
//! stepping, text format, validation) need `capillary::CapillaryNetwork` and the
//! transient solver and are `pending` stubs at the bottom; the validation and
//! text-format cases run in `validation_and_text_format`.

use openflume_core::components::capillary_channel::FillSide;
use openflume_core::components::{
    BranchComponent, CapillaryChannel, CapillaryChannelOptions, DropContext, rect_burst_pressure,
    rect_capillary_pressure, rect_laminar_resistance,
};
use openflume_core::dual::{Dual, variable};
use openflume_core::schema::{CapillaryChannelStatus, ChannelEnd, StopValve};

const MU: f64 = 1e-3;
const RHO: f64 = 998.0;
const GAMMA: f64 = 0.072;
const W: f64 = 100e-6;
const H: f64 = 50e-6;

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.powi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

fn cosd(a: f64) -> f64 {
    (a * std::f64::consts::PI / 180.0).cos()
}

fn channel(extra: impl FnOnce(&mut CapillaryChannelOptions)) -> CapillaryChannel {
    let mut o = CapillaryChannelOptions {
        width: W,
        height: H,
        length: 5e-3,
        contact_angle: 30.0,
        ..CapillaryChannelOptions::default()
    };
    extra(&mut o);
    CapillaryChannel::new(&o)
}

mod young_laplace_capillary_pressure_and_stop_valve_burst_pressure {
    use super::*;

    #[test]
    fn evaluates_the_rectangular_meniscus_young_laplace_law_per_wall() {
        let pc30 = rect_capillary_pressure(W, H, GAMMA, 30.0, 30.0, 30.0);
        close(
            pc30,
            GAMMA * ((2.0 * cosd(30.0)) / H + (2.0 * cosd(30.0)) / W),
            9,
        );
        // Glass floor (20°), PDMS roof and sides (105°).
        let mixed = rect_capillary_pressure(W, H, GAMMA, 105.0, 20.0, 105.0);
        close(
            mixed,
            GAMMA * ((cosd(105.0) + cosd(20.0)) / H + (2.0 * cosd(105.0)) / W),
            9,
        );
    }

    #[test]
    fn reproduces_cho_et_al_2007_burst_pressure() {
        // ΔP_b = −2γ[cos θ*/w + cos θ/h], θ* = min(θ+β, 180°)
        for (theta, beta) in [(80.0, 90.0), (100.0, 45.0), (120.0, 90.0)] {
            let reference =
                -2.0 * GAMMA * (cosd(f64::min(theta + beta, 180.0)) / W + cosd(theta) / H);
            close(
                rect_burst_pressure(W, H, GAMMA, theta, theta, theta, beta),
                reference,
                9,
            );
        }
        // A strongly wetting floor/roof defeats a planar expansion.
        assert!(rect_burst_pressure(W, H, GAMMA, 30.0, 30.0, 30.0, 90.0) < 0.0);
    }
}

mod component_construction {
    use super::*;

    #[test]
    fn defaults_follow_the_documented_constants() {
        let c = channel(|_| {});
        assert_eq!(c.surface_tension, 0.072);
        assert_eq!(c.gas_viscosity, 1.81e-5);
        assert_eq!(c.initial_fill, 0.0);
        assert_eq!(c.initial_fill_from, ChannelEnd::From);
        assert_eq!(c.status, CapillaryChannelStatus::Dry);
        assert_eq!(c.side, FillSide::None);
        assert_eq!(c.fill_fraction(), 0.0);
        assert!(!c.closed());
        assert_eq!(c.default_initial_mdot(), Some(1e-9));
        assert!(c.exact_near_zero_flow());
        assert_eq!(c.area(), Some(W * H));
        close(
            c.capillary_pressure,
            rect_capillary_pressure(W, H, GAMMA, 30.0, 30.0, 30.0),
            9,
        );
        close(
            c.gas_resistance(),
            rect_laminar_resistance(W, H, 5e-3, 1.81e-5),
            3,
        );
    }

    #[test]
    fn per_wall_contact_angles_and_capillary_pressure_override() {
        let c = channel(|o| {
            o.contact_angle_top = Some(105.0);
            o.contact_angle_bottom = Some(20.0);
            o.contact_angle_sides = Some(105.0);
        });
        close(
            c.capillary_pressure,
            GAMMA * ((cosd(105.0) + cosd(20.0)) / H + (2.0 * cosd(105.0)) / W),
            9,
        );
        let c = channel(|o| o.capillary_pressure = Some(-1234.0));
        assert_eq!(c.capillary_pressure, -1234.0);
    }

    #[test]
    fn stop_valve_resolves_its_burst_pressure_and_is_disabled_when_not_positive() {
        // Hydrophobic channel: the abrupt expansion holds the front.
        let c = channel(|o| {
            o.contact_angle = 100.0;
            o.stop_valve = Some(StopValve {
                end: None,
                expansion_angle: None,
                burst_pressure: None,
            });
        });
        let sv = c.stop_valve.expect("valve resolves");
        assert_eq!(sv.end, ChannelEnd::To);
        close(
            sv.burst_pressure,
            rect_burst_pressure(W, H, GAMMA, 100.0, 100.0, 100.0, 90.0),
            9,
        );
        assert_eq!(c.burst_pressure_at(ChannelEnd::To), Some(sv.burst_pressure));
        assert_eq!(c.burst_pressure_at(ChannelEnd::From), None);
        // A strongly wetting channel: the geometric burst pressure is ≤ 0 ⇒ no valve.
        let c = channel(|o| {
            o.stop_valve = Some(StopValve {
                end: None,
                expansion_angle: None,
                burst_pressure: None,
            });
        });
        assert!(c.stop_valve.is_none());
        // An explicit burst pressure always wins.
        let c = channel(|o| {
            o.stop_valve = Some(StopValve {
                end: Some(ChannelEnd::From),
                expansion_angle: None,
                burst_pressure: Some(500.0),
            });
        });
        assert_eq!(c.burst_pressure_at(ChannelEnd::From), Some(500.0));
    }
}

mod pressure_drop_per_state {
    use super::*;

    fn ctx() -> DropContext<'static> {
        DropContext::default()
    }

    #[test]
    fn pressure_drop_dual_matches_the_scalar_law_and_its_derivative_in_every_state() {
        let mut c = channel(|o| {
            o.contact_angle = 40.0;
            o.elevation_change = Some(2e-3);
        });
        let cases = [
            (CapillaryChannelStatus::Dry, FillSide::None, 0.0),
            (CapillaryChannelStatus::Filling, FillSide::From, 2e-3),
            (CapillaryChannelStatus::Filling, FillSide::To, 1e-3),
            (CapillaryChannelStatus::Full, FillSide::From, 5e-3),
            (CapillaryChannelStatus::PinnedInlet, FillSide::From, 0.0),
            (CapillaryChannelStatus::PinnedOutlet, FillSide::From, 5e-3),
            (CapillaryChannelStatus::Trapped, FillSide::From, 3e-3),
        ];
        for (status, side, fill) in cases {
            c.status = status;
            c.side = side;
            c.fill = fill;
            for m in [-3e-9, 0.0, 2e-9, 5e-5] {
                let d = c
                    .pressure_drop_dual(variable(m), Dual::from(RHO), Dual::from(MU), &ctx())
                    .unwrap();
                let v = c.pressure_drop(m, RHO, MU, &ctx()).unwrap();
                close(d.v, v, 9);
                let h = 1e-12;
                let fd = (c.pressure_drop(m + h, RHO, MU, &ctx()).unwrap()
                    - c.pressure_drop(m - h, RHO, MU, &ctx()).unwrap())
                    / (2.0 * h);
                assert!(
                    ((d.d - fd) / fd).abs() < 1e-5,
                    "{status:?} m={m}: {} vs {fd}",
                    d.d
                );
            }
        }
    }

    #[test]
    fn filling_state_is_the_documented_momentum_balance() {
        // P_from − P_to = R_liq(s) Q + R_gas(L − s) Q − side·P_cap + ρ g Δz s/L
        let mut c = channel(|o| o.elevation_change = Some(1e-3));
        c.status = CapillaryChannelStatus::Filling;
        c.side = FillSide::To;
        c.fill = 2e-3;
        let (mdot, s, l) = (4e-9, 2e-3, 5e-3);
        let q = mdot / RHO;
        let r_liq = rect_laminar_resistance(W, H, s, MU);
        let r_gas = rect_laminar_resistance(W, H, l - s, 1.81e-5);
        let expect = r_liq * q + r_gas * q + c.capillary_pressure + RHO * 9.80665 * 1e-3 * s / l;
        let got = c.pressure_drop(mdot, RHO, MU, &ctx()).unwrap();
        assert!(((got - expect) / expect).abs() < 1e-9, "{got} vs {expect}");
        assert!((c.fill_fraction() - 0.4).abs() < 1e-15);
    }

    #[test]
    fn closed_states_leak_at_1e_6_of_the_open_channel() {
        let mut c = channel(|_| {});
        c.status = CapillaryChannelStatus::PinnedInlet;
        assert!(c.closed());
        let m = 1e-9;
        let leak = c.pressure_drop(m, RHO, MU, &ctx()).unwrap();
        let open = c.liquid_resistance(MU) * (m / RHO);
        assert!(((leak / open) - 1e6).abs() < 1.0);
    }

    #[test]
    fn snapshot_restore_round_trips_the_fill_state() {
        let mut c = channel(|_| {});
        c.status = CapillaryChannelStatus::Filling;
        c.side = FillSide::From;
        c.fill = 1.5e-3;
        let snap = c.snapshot_state().unwrap();
        c.status = CapillaryChannelStatus::Full;
        c.side = FillSide::To;
        c.fill = 5e-3;
        c.restore_state(snap.as_ref());
        assert_eq!(
            (c.status, c.side, c.fill),
            (CapillaryChannelStatus::Filling, FillSide::From, 1.5e-3)
        );
    }
}

mod pending {
    macro_rules! pending {
        ($($name:ident: $why:literal => $what:literal,)*) => {$(
            #[test]
            #[ignore = $why]
            fn $name() {
                unimplemented!($what);
            }
        )*};
    }
    pending! {
        follows_the_washburn_law_at_any_step_size: "pending: capillary + transient port" => "capillary filling › Washburn",
        fills_a_channel_whose_branch_points_at_the_reservoir: "pending: capillary + transient port" => "capillary filling › liquid enters at `to`",
        couples_to_the_network_through_its_thevenin_resistance: "pending: capillary + transient port" => "capillary filling › Thevenin",
        is_volume_exact_under_a_syringe_pump: "pending: capillary + transient port" => "capillary filling › syringe pump / hydrophobic entrance",
        converges_first_order_to_the_coupled_ode_when_fronts_interact: "pending: capillary + transient port" => "capillary filling › shared feed",
        rises_to_jurins_height_without_overshoot: "pending: capillary + transient port" => "capillary filling › Jurin",
        splits_symmetrically_at_a_t_junction: "pending: capillary + transient port" => "capillary filling › T-junction",
        holds_a_meniscus_at_a_hydrophobic_entrance: "pending: capillary + transient port" => "pinning › hydrophobic entrance",
        bursts_a_stop_valve_at_the_cho_burst_pressure: "pending: capillary + transient port" => "pinning › stop valve burst",
        releases_a_stop_valve_when_liquid_reaches_its_exit_trigger_valve: "pending: capillary + transient port" => "pinning › trigger valve",
        detects_gas_trapped_when_two_fronts_close_a_loop: "pending: capillary + transient port" => "pinning › air trap",
        steady_solve_reports_the_instantaneous_flow_at_the_initial_fill_state: "pending: solver port" => "solver integration › steady",
        adaptive_stepping_agrees_with_the_washburn_reference: "pending: capillary + transient port" => "solver integration › adaptive",
        is_transactional_across_adaptive_candidates: "pending: capillary + transient port" => "solver integration › snapshot/advance/restore",
        progress_snapshots_carry_capillary_histories: "pending: capillary + transient port" => "solver integration › progress snapshots",
        gives_the_solver_an_analytic_jacobian_that_matches_finite_differences: "pending: solver port" => "solver integration › probeJacobians",
    }
}

/// `capillary validation and text format` of `capillaryChannel.test.ts`.
mod validation_and_text_format {
    use openflume_core::config::decode_network_config;
    use openflume_core::text::{parse_text, serialize_text};
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    const P0: f64 = 101325.0;

    /// `cap(extra)`: a 100 µm × 50 µm × 5 mm channel at 30° contact angle.
    fn cap(extra: Value) -> Value {
        let mut c = json!({
            "type": "capillaryChannel", "width": 100e-6, "height": 50e-6,
            "length": 5e-3, "contactAngle": 30,
        });
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    }

    /// `net(nodes, branches)`: nodes are `(id, internal, wet)`.
    fn net(nodes: &[(&str, bool, Option<bool>)], branches: &[(&str, &str, &str, Value)]) -> Value {
        json!({
            "meta": { "name": "capillary", "version": 2 },
            "settings": { "mode": "transient", "tolerance": 1e-9, "maxIterations": 200,
                          "dt": 1e-3, "endTime": 0.1 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes.iter().map(|(id, internal, wet)| {
                let mut n = json!({
                    "id": id, "type": if *internal { "internal" } else { "boundary" },
                    "x": 0, "y": 0, "pressure": P0, "temperature": 300,
                });
                if *internal { n["volume"] = json!(1e-12); }
                if let Some(w) = wet { n["initiallyWet"] = json!(w); }
                n
            }).collect::<Vec<_>>(),
            "branches": branches.iter().map(|(id, from, to, c)| {
                json!({ "id": id, "from": from, "to": to, "component": c })
            }).collect::<Vec<_>>(),
        })
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    #[test]
    fn requires_an_incompressible_liquid() {
        let mut cfg = net(
            &[("in", false, Some(true)), ("out", false, None)],
            &[("c", "in", "out", cap(json!({})))],
        );
        cfg["fluid"] = json!({ "model": "idealGas", "preset": "air" });
        assert!(
            validate(&cfg)
                .iter()
                .any(|e| e.contains("requires an incompressible"))
        );
    }

    #[test]
    fn forbids_ordinary_components_on_dry_nodes() {
        let cfg = net(
            &[
                ("in", false, Some(true)),
                ("J", true, Some(false)),
                ("out", false, None),
            ],
            &[
                ("c", "in", "J", cap(json!({}))),
                (
                    "p",
                    "J",
                    "out",
                    json!({ "type": "pipe", "length": 0.01, "diameter": 1e-4, "roughness": 0 }),
                ),
            ],
        );
        assert!(
            validate(&cfg)
                .iter()
                .any(|e| e.starts_with("Node J starts dry"))
        );
    }

    #[test]
    fn rejects_initial_states_that_enclose_gas_or_start_liquid_at_a_dry_node() {
        let cfg = net(
            &[
                ("a", false, Some(true)),
                ("b", false, Some(true)),
                ("c", false, None),
                ("d", false, None),
            ],
            &[
                ("between", "a", "b", cap(json!({}))),
                ("partial", "a", "b", cap(json!({ "initialFill": 0.5 }))),
                ("fromDry", "c", "d", cap(json!({ "initialFill": 0.3 }))),
                ("primed", "a", "b", cap(json!({ "initialFill": 1 }))),
            ],
        );
        let errs = validate(&cfg);
        assert!(
            errs.iter()
                .any(|e| e.contains("between starts empty between two wet"))
        );
        assert!(
            errs.iter()
                .any(|e| e.contains("partial starts partly filled"))
        );
        assert!(
            errs.iter()
                .any(|e| e.contains("fromDry starts 30% filled from node c"))
        );
        assert!(
            !errs
                .iter()
                .any(|e| e.starts_with("Capillary channel primed"))
        );
    }

    #[test]
    fn rejects_a_stop_valve_that_cannot_hold_a_meniscus_and_out_of_range_parameters() {
        // `stopValve.end: "middle"` of the TS case is a decode error here
        // (closed enum); the other out-of-range parameters are validated.
        let mut cfg = net(
            &[("in", false, Some(true)), ("out", false, None)],
            &[
                ("weak", "in", "out", cap(json!({ "stopValve": {} }))),
                (
                    "bad",
                    "in",
                    "out",
                    cap(
                        json!({ "contactAngle": 200, "gasViscosity": 0, "initialFill": 2,
                             "stopValve": { "end": "middle", "burstPressure": -5 } }),
                    ),
                ),
            ],
        );
        assert!(decode_network_config(&cfg).is_err());
        cfg["branches"][1]["component"]["stopValve"]["end"] = json!("to");
        let errs = validate(&cfg);
        assert!(
            errs.iter()
                .any(|e| e.contains("weak stopValve cannot hold"))
        );
        for frag in [
            "bad contactAngle",
            "bad gasViscosity",
            "bad initialFill",
            "bad stopValve.burstPressure",
        ] {
            assert!(errs.iter().any(|e| e.contains(frag)), "{frag}: {errs:?}");
        }
    }

    #[test]
    fn round_trips_through_the_fn_text_projection_stop_valve_and_wetness_included() {
        let cfg = decode_network_config(&net(
            &[("in", false, Some(true)), ("out", false, Some(false))],
            &[(
                "c",
                "in",
                "out",
                cap(
                    json!({ "contactAngle": 100, "contactAngleBottom": 60, "initialFill": 0.25,
                           "stopValve": { "end": "to", "expansionAngle": 60 } }),
                ),
            )],
        ))
        .unwrap();
        let parsed = parse_text(&serialize_text(&cfg));
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let parsed = parsed.config.unwrap();
        assert_eq!(parsed.branches[0].component, cfg.branches[0].component);
        let wet: Vec<_> = parsed.nodes.iter().map(|n| n.initially_wet).collect();
        assert_eq!(wet, [Some(true), Some(false)]);
    }
}
