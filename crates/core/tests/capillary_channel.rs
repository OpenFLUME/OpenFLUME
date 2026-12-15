//! Port of `capillaryChannel.test.ts` — the component-level parts
//! (Young–Laplace / Cho et al. thresholds, the per-state pressure drop and
//! its dual twin, snapshot/restore).  The dynamic cases (Washburn filling,
//! Jurin rise, T-junction splitting, pinning/valves/air traps, adaptive
//! stepping, text format, validation) run through the solvers in `dynamic_network_cases`; the validation and
//! text-format cases run in `validation_and_text_format`.

use openflume_core::components::capillary_channel::FillSide;
use openflume_core::components::{
    BranchComponent, CapillaryChannel, CapillaryChannelOptions, DropContext, rect_burst_pressure,
    rect_capillary_pressure, rect_laminar_resistance,
};
use openflume_core::dual::{Dual, variable};
use openflume_core::math::DetMath;
use openflume_core::schema::{CapillaryChannelStatus, ChannelEnd, StopValve};

const MU: f64 = 1e-3;
const RHO: f64 = 998.0;
const GAMMA: f64 = 0.072;
const W: f64 = 100e-6;
const H: f64 = 50e-6;

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

fn cosd(a: f64) -> f64 {
    (a * std::f64::consts::PI / 180.0).dcos()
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

/// The dynamic cases of `capillaryChannel.test.ts`: every one is checked
/// against a closed-form reference (Washburn with the displaced air's viscous
/// resistance, the Thevenin-coupled variant, syringe filling, Jurin's height,
/// Young–Laplace / Cho et al. burst thresholds).
mod dynamic_network_cases {
    use super::*;
    use openflume_core::schema::{CapillaryEventKind, NetworkConfig, TransientResult};
    use openflume_core::solver::{
        ProbeOptions, build_solver_context, create_initial_state, probe_jacobians, solve_steady,
    };
    use openflume_core::transient::{
        TransientOptions, advance_stateful_components, restore_stateful_components,
        snapshot_stateful_components, solve_transient,
    };
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    const P0: f64 = 101325.0;
    const MU_G: f64 = 1.81e-5;
    const A: f64 = W * H;

    fn cfg_of(v: Value) -> NetworkConfig {
        openflume_core::config::decode_network_config(&v).unwrap()
    }

    /// `cap(extra)`: a 100 µm × 50 µm × 5 mm channel at 30° contact angle.
    fn cap(extra: Value) -> Value {
        let mut c = json!({ "type": "capillaryChannel", "width": W, "height": H, "length": 5e-3, "contactAngle": 30 });
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    }

    #[derive(Default, Clone)]
    struct Nd {
        internal: bool,
        p: Option<f64>,
        wet: Option<bool>,
        schedule: Option<Value>,
    }

    fn nd(internal: bool, p: Option<f64>, wet: Option<bool>) -> Nd {
        Nd {
            internal,
            p,
            wet,
            schedule: None,
        }
    }

    /// `net(nodes, branches, settings)`.
    fn net(
        nodes: &[(&str, Nd)],
        branches: &[(&str, &str, &str, Value)],
        settings: Value,
    ) -> NetworkConfig {
        let mut st = json!({ "mode": "transient", "tolerance": 1e-9, "maxIterations": 200, "dt": 1e-3, "endTime": 0.1 });
        for (k, v) in settings.as_object().unwrap() {
            st[k] = v.clone();
        }
        cfg_of(json!({
            "meta": { "name": "capillary", "version": 2 },
            "settings": st,
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes.iter().map(|(id, n)| {
                let mut v = json!({ "id": id, "type": if n.internal { "internal" } else { "boundary" },
                    "x": 0, "y": 0, "pressure": n.p.unwrap_or(P0), "temperature": 300 });
                if n.internal { v["volume"] = json!(1e-12); }
                if let Some(w) = n.wet { v["initiallyWet"] = json!(w); }
                if let Some(s) = &n.schedule { v["pressureSchedule"] = s.clone(); }
                v
            }).collect::<Vec<_>>(),
            "branches": branches.iter().map(|(id, f, t, c)| json!({ "id": id, "from": f, "to": t, "component": c })).collect::<Vec<_>>()
        }))
    }

    fn solve(c: &NetworkConfig) -> TransientResult {
        assert_eq!(validate_network(c), Vec::<String>::new());
        let r = solve_transient(c, TransientOptions::default()).unwrap();
        assert!(r.converged);
        assert!(r.capillary.is_some());
        r
    }

    fn events(
        r: &TransientResult,
        kind: Option<CapillaryEventKind>,
    ) -> Vec<&openflume_core::schema::CapillaryEvent> {
        r.capillary
            .as_ref()
            .unwrap()
            .events
            .iter()
            .filter(|e| kind.is_none_or(|k| e.kind == k))
            .collect()
    }

    fn pc30() -> f64 {
        rect_capillary_pressure(W, H, GAMMA, 30.0, 30.0, 30.0)
    }
    fn rl() -> f64 {
        rect_laminar_resistance(W, H, 1.0, MU) // per metre
    }
    fn rg() -> f64 {
        rect_laminar_resistance(W, H, 1.0, MU_G)
    }

    /// Washburn time to reach s in a channel of length L between equal
    /// pressures (air resistance included): (R_u + r_g·L)·s + (r_l − r_g)·s²/2.
    fn washburn_t(s: f64, l: f64, pc: f64, ru: f64, dp: f64) -> f64 {
        (A * ((ru + rg() * l) * s + ((rl() - rg()) * s * s) / 2.0)) / (dp + pc)
    }

    fn fill_of<'a>(r: &'a TransientResult, id: &str) -> &'a Vec<f64> {
        &r.capillary.as_ref().unwrap().branches[id].fill
    }

    fn assert_washburn_track(r: &TransientResult, id: &str, l: f64, scale: f64, ru: f64, dp: f64) {
        let fill = fill_of(r, id);
        for (i, t) in r.times.iter().enumerate() {
            if fill[i] > 0.0 && fill[i] < 1.0 {
                assert!(
                    (t - washburn_t(fill[i] * l, l, pc30(), ru, dp)).abs() / scale < 1e-6,
                    "i={i}"
                );
            }
        }
    }

    const L: f64 = 0.01;

    fn t_fill() -> f64 {
        washburn_t(L, L, pc30(), 0.0, 0.0)
    }

    fn washburn_net(dt: f64, flip: bool) -> NetworkConfig {
        let c = cap(json!({ "length": L }));
        net(
            &[
                ("in", nd(false, None, Some(true))),
                ("out", nd(false, None, None)),
            ],
            &[if flip {
                ("c", "out", "in", c)
            } else {
                ("c", "in", "out", c)
            }],
            json!({ "dt": dt, "endTime": t_fill() * 1.2 }),
        )
    }

    #[test]
    fn follows_the_washburn_law_at_any_step_size() {
        let tf = t_fill();
        for dt in [tf / 4.0, tf / 40.0, tf / 400.0] {
            let r = solve(&washburn_net(dt, false));
            assert_washburn_track(&r, "c", L, tf, 0.0, 0.0);
            let arrival = events(&r, Some(CapillaryEventKind::NodeWetted));
            assert_eq!(arrival.len(), 1);
            assert_eq!(arrival[0].node, "out");
            assert!((arrival[0].time - tf).abs() / tf < 1e-4);
            let cb = &r.capillary.as_ref().unwrap().branches["c"];
            assert_eq!(*cb.status.last().unwrap(), CapillaryChannelStatus::Full);
            assert!(
                *r.capillary.as_ref().unwrap().nodes["out"]
                    .wet
                    .last()
                    .unwrap()
            );
        }
    }

    #[test]
    fn fills_a_channel_whose_branch_points_at_the_reservoir() {
        let tf = t_fill();
        let r = solve(&washburn_net(tf / 40.0, true));
        let b = &r.capillary.as_ref().unwrap().branches["c"];
        assert_eq!(b.fill_end[1], Some(ChannelEnd::To));
        assert!(r.branches["c"].mdot[1] < 0.0);
        assert_washburn_track(&r, "c", L, tf, 0.0, 0.0);
    }

    #[test]
    fn couples_to_the_network_through_its_thevenin_resistance() {
        // Pressurised reservoir → resistive feed channel → wet node → capillary.
        let lf = 0.02;
        let ru = rect_laminar_resistance(50e-6, 20e-6, lf, MU);
        let dp = 500.0;
        let t_end = washburn_t(L, L, pc30(), ru, dp);
        let r = solve(&net(
            &[
                ("res", nd(false, Some(P0 + dp), None)),
                ("J", nd(true, None, None)),
                ("vent", nd(false, None, None)),
            ],
            &[
                (
                    "feed",
                    "res",
                    "J",
                    json!({ "type": "rectChannel", "width": 50e-6, "height": 20e-6, "length": lf }),
                ),
                ("c", "J", "vent", cap(json!({ "length": L }))),
            ],
            json!({ "dt": t_end / 25.0, "endTime": t_end * 1.1 }),
        ));
        assert_washburn_track(&r, "c", L, t_end, ru, dp);
        assert!(
            (events(&r, Some(CapillaryEventKind::NodeWetted))[0].time - t_end).abs() / t_end < 1e-4
        );
    }

    #[test]
    fn is_volume_exact_under_a_syringe_pump() {
        let q = 1e-9 / 60.0; // 1 µL/min
        for theta in [60.0, 100.0] {
            let r = solve(&net(
                &[
                    ("src", nd(false, None, Some(true))),
                    ("in", nd(true, None, Some(true))),
                    ("out", nd(false, None, None)),
                ],
                &[
                    (
                        "pump",
                        "src",
                        "in",
                        json!({ "type": "flowSource", "massFlow": q * RHO }),
                    ),
                    ("c", "in", "out", cap(json!({ "contactAngle": theta }))),
                ],
                json!({ "dt": 0.02, "endTime": 1.6 }),
            ));
            let fill = fill_of(&r, "c");
            for (i, t) in r.times.iter().enumerate() {
                if fill[i] < 1.0 {
                    assert!(
                        (fill[i] - (q * t) / (A * 5e-3)).abs() < 1e-6,
                        "theta {theta} i={i}"
                    );
                }
            }
            let t0 = events(&r, Some(CapillaryEventKind::NodeWetted))[0].time;
            assert!((t0 - (A * 5e-3) / q).abs() < 0.5e-4, "{t0}");
        }
    }

    #[test]
    fn converges_first_order_to_the_coupled_ode_when_fronts_interact() {
        // Two primed channels drawing from one resistive feed: each front's
        // speed depends on the other's through the junction pressure.
        let dp = 3000.0;
        let ru = rect_laminar_resistance(60e-6, 30e-6, 0.01, MU);
        struct Ch {
            a: f64,
            l: f64,
            rl: f64,
            rg: f64,
            pc: f64,
            w: f64,
            h: f64,
        }
        let mk = |w: f64, h: f64, l: f64| Ch {
            a: w * h,
            l,
            rl: rect_laminar_resistance(w, h, 1.0, MU),
            rg: rect_laminar_resistance(w, h, 1.0, MU_G),
            pc: rect_capillary_pressure(w, h, GAMMA, 30.0, 30.0, 30.0),
            w,
            h,
        };
        let (ca, cb) = (mk(100e-6, 50e-6, 8e-3), mk(60e-6, 50e-6, 6e-3));
        let rate = |sa: f64, sb: f64| -> (f64, f64) {
            let r = |q: &Ch, x: f64| q.rg * q.l + (q.rl - q.rg) * x;
            let (ga, gb) = (1.0 / r(&ca, sa), 1.0 / r(&cb, sb));
            let pj = (dp / ru - ga * ca.pc - gb * cb.pc) / (1.0 / ru + ga + gb);
            ((ga * (pj + ca.pc)) / ca.a, (gb * (pj + cb.pc)) / cb.a)
        };
        let reference = |times: &[f64]| -> Vec<(f64, f64)> {
            let (mut sa, mut sb, mut t) = (0.3 * ca.l, 0.3 * cb.l, 0.0);
            let h = 1e-5;
            times
                .iter()
                .map(|tq| {
                    while t + h <= tq + 1e-15 {
                        let k1 = rate(sa, sb);
                        let k2 = rate(sa + (h / 2.0) * k1.0, sb + (h / 2.0) * k1.1);
                        let k3 = rate(sa + (h / 2.0) * k2.0, sb + (h / 2.0) * k2.1);
                        let k4 = rate(sa + h * k3.0, sb + h * k3.1);
                        sa += (h / 6.0) * (k1.0 + 2.0 * k2.0 + 2.0 * k3.0 + k4.0);
                        sb += (h / 6.0) * (k1.1 + 2.0 * k2.1 + 2.0 * k3.1 + k4.1);
                        t += h;
                    }
                    (sa, sb)
                })
                .collect()
        };
        let worst = |n: usize| -> f64 {
            let t_end = 0.18; // before either front reaches its vent
            let r = solve(&net(
                &[
                    ("res", nd(false, Some(P0 + dp), None)),
                    ("J", nd(true, None, None)),
                    ("va", nd(false, None, None)),
                    ("vb", nd(false, None, None)),
                ],
                &[
                    (
                        "feed",
                        "res",
                        "J",
                        json!({ "type": "rectChannel", "width": 60e-6, "height": 30e-6, "length": 0.01 }),
                    ),
                    (
                        "a",
                        "J",
                        "va",
                        cap(
                            json!({ "width": ca.w, "height": ca.h, "length": ca.l, "initialFill": 0.3 }),
                        ),
                    ),
                    (
                        "b",
                        "J",
                        "vb",
                        cap(
                            json!({ "width": cb.w, "height": cb.h, "length": cb.l, "initialFill": 0.3 }),
                        ),
                    ),
                ],
                json!({ "dt": t_end / n as f64, "endTime": t_end }),
            ));
            assert!(events(&r, None).is_empty());
            let rf = reference(&r.times);
            let (fa, fb) = (fill_of(&r, "a"), fill_of(&r, "b"));
            (0..r.times.len())
                .map(|i| {
                    ((fa[i] * ca.l - rf[i].0).abs() / ca.l)
                        .max((fb[i] * cb.l - rf[i].1).abs() / cb.l)
                })
                .fold(0.0, f64::max)
        };
        let (coarse, fine) = (worst(20), worst(80));
        assert!(fine < 5e-3, "{fine}");
        assert!(coarse / fine > 3.0, "{coarse} / {fine}"); // first order in dt
    }

    #[test]
    fn rises_to_jurins_height_without_overshoot() {
        let w = 500e-6;
        let pc = rect_capillary_pressure(w, w, GAMMA, 30.0, 30.0, 30.0);
        let h_eq = pc / (RHO * 9.80665);
        let r = solve(&net(
            &[
                ("pool", nd(false, None, Some(true))),
                ("top", nd(false, None, None)),
            ],
            &[(
                "c",
                "pool",
                "top",
                cap(json!({ "width": w, "height": w, "length": 0.1, "elevationChange": 0.1 })),
            )],
            json!({ "dt": 0.5, "endTime": 120.0 }),
        ));
        let rise: Vec<f64> = fill_of(&r, "c").iter().map(|f| f * 0.1).collect();
        for i in 1..rise.len() {
            assert!(rise[i] >= rise[i - 1] - 1e-15, "i={i}");
            assert!(rise[i] <= h_eq * (1.0 + 1e-9), "i={i}");
        }
        assert!((rise.last().unwrap() - h_eq).abs() / h_eq < 1e-6);
    }

    #[test]
    fn splits_symmetrically_at_a_t_junction() {
        let r = solve(&net(
            &[
                ("in", nd(false, None, Some(true))),
                ("J", nd(true, None, None)),
                ("v1", nd(false, None, None)),
                ("v2", nd(false, None, None)),
            ],
            &[
                ("feed", "in", "J", cap(json!({ "length": 3e-3 }))),
                ("a", "J", "v1", cap(json!({}))),
                ("b", "J", "v2", cap(json!({}))),
            ],
            json!({ "dt": 2e-4, "endTime": 0.15 }),
        ));
        let (fa, fb) = (fill_of(&r, "a"), fill_of(&r, "b"));
        for i in 0..fa.len() {
            assert!((fa[i] - fb[i]).abs() < 0.5e-12, "i={i}");
        }
        let wetted = events(&r, Some(CapillaryEventKind::NodeWetted));
        assert_eq!(
            wetted.iter().map(|e| e.node.as_str()).collect::<Vec<_>>(),
            ["J", "v1", "v2"]
        );
        assert!((wetted[1].time - wetted[2].time).abs() < 0.5e-12);
        assert_eq!(
            *r.capillary.as_ref().unwrap().branches["a"]
                .status
                .last()
                .unwrap(),
            CapillaryChannelStatus::Full
        );
    }

    #[test]
    fn holds_a_meniscus_at_a_hydrophobic_entrance() {
        let pc = rect_capillary_pressure(W, H, GAMMA, 110.0, 110.0, 110.0);
        assert!(pc < 0.0);
        let mut inlet = nd(false, None, Some(true));
        inlet.schedule = Some(json!([[0, P0], [1, P0 - 2.0 * pc]]));
        let r = solve(&net(
            &[("in", inlet), ("out", nd(false, None, None))],
            &[("c", "in", "out", cap(json!({ "contactAngle": 110 })))],
            json!({ "dt": 1e-3, "endTime": 0.8 }),
        ));
        let released = events(&r, Some(CapillaryEventKind::Released));
        assert_eq!(events(&r, Some(CapillaryEventKind::Pinned))[0].time, 0.0);
        assert_eq!(released.len(), 1);
        // Ramp crosses −P_cap at t = 0.5; detected at the end of that step.
        assert!(
            released[0].time >= 0.5 && released[0].time <= 0.5 + 2e-3,
            "{}",
            released[0].time
        );
        // While pinned, the closed channel passes only the ~1e-6 leak of the
        // open channel at the same ΔP.
        let i = r.times.iter().position(|t| *t >= 0.25).unwrap();
        let d_p = r.nodes["in"].pressure[i] - P0;
        let open = (d_p * RHO) / (rl() * 5e-3);
        assert!(r.branches["c"].mdot[i].abs() < 2e-6 * open);
    }

    #[test]
    fn bursts_a_stop_valve_at_the_cho_burst_pressure() {
        let pb = rect_burst_pressure(W, H, GAMMA, 80.0, 80.0, 80.0, 90.0);
        assert!(pb > 0.0);
        let mut inlet = nd(false, None, Some(true));
        inlet.schedule = Some(json!([[0, P0], [0.2, P0], [1.2, P0 + 2.0 * pb]]));
        let r = solve(&net(
            &[("in", inlet), ("out", nd(false, None, None))],
            &[(
                "c",
                "in",
                "out",
                cap(json!({ "contactAngle": 80, "stopValve": {} })),
            )],
            json!({ "dt": 1e-3, "endTime": 1.2 }),
        ));
        let pinned = events(&r, Some(CapillaryEventKind::Pinned));
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].node, "out");
        let burst = events(&r, Some(CapillaryEventKind::Burst));
        assert_eq!(burst.len(), 1);
        assert!(
            burst[0].time >= 0.7 && burst[0].time <= 0.7 + 2e-3,
            "{}",
            burst[0].time
        );
        let before = r.times.iter().position(|t| *t >= 0.6).unwrap();
        let cap_r = r.capillary.as_ref().unwrap();
        assert_eq!(
            cap_r.branches["c"].status[before],
            CapillaryChannelStatus::PinnedOutlet
        );
        assert!(!cap_r.nodes["out"].wet[before]);
        assert!(*cap_r.nodes["out"].wet.last().unwrap());
    }

    #[test]
    fn releases_a_stop_valve_when_liquid_reaches_its_exit_trigger_valve() {
        let r = solve(&net(
            &[
                ("in", nd(false, None, Some(true))),
                ("J", nd(true, None, None)),
                ("vent", nd(false, None, None)),
            ],
            &[
                (
                    "A",
                    "in",
                    "J",
                    cap(
                        json!({ "length": 3e-3, "contactAngle": 80, "stopValve": { "end": "to" } }),
                    ),
                ),
                ("B", "in", "J", cap(json!({ "length": 8e-3 }))),
                ("out", "J", "vent", cap(json!({}))),
            ],
            json!({ "dt": 5e-4, "endTime": 0.4 }),
        ));
        let seq: Vec<_> = events(&r, None)
            .into_iter()
            .filter(|e| e.kind != CapillaryEventKind::Released)
            .collect();
        let pin_a = seq
            .iter()
            .position(|e| e.kind == CapillaryEventKind::Pinned && e.branch == "A" && e.node == "J");
        let wet_j = seq
            .iter()
            .position(|e| e.kind == CapillaryEventKind::NodeWetted && e.node == "J");
        let trig = seq
            .iter()
            .position(|e| e.kind == CapillaryEventKind::Triggered);
        let (pin_a, wet_j, trig) = (pin_a.unwrap(), wet_j.unwrap(), trig.unwrap());
        assert!(wet_j > pin_a);
        assert_eq!(seq[wet_j].branch, "B");
        assert_eq!(seq[trig].branch, "A");
        assert_eq!(seq[trig].time, seq[wet_j].time);
        assert!(events(&r, Some(CapillaryEventKind::AirTrapped)).is_empty());
        let caps = &r.capillary.as_ref().unwrap().branches;
        for id in ["A", "B", "out"] {
            assert_eq!(
                *caps[id].status.last().unwrap(),
                CapillaryChannelStatus::Full,
                "{id}"
            );
        }
    }

    #[test]
    fn detects_gas_trapped_when_two_fronts_close_a_loop() {
        let r = solve(&net(
            &[
                ("in", nd(false, None, Some(true))),
                ("J", nd(true, None, None)),
                ("vent", nd(false, None, None)),
            ],
            &[
                ("short", "in", "J", cap(json!({ "length": 3e-3 }))),
                ("long", "in", "J", cap(json!({ "length": 8e-3 }))),
                ("out", "J", "vent", cap(json!({}))),
            ],
            json!({ "dt": 5e-4, "endTime": 0.2 }),
        ));
        let trapped = events(&r, Some(CapillaryEventKind::AirTrapped));
        assert_eq!(trapped.len(), 1);
        assert_eq!(
            (trapped[0].branch.as_str(), trapped[0].node.as_str()),
            ("long", "J")
        );
        let long = &r.capillary.as_ref().unwrap().branches["long"];
        assert_eq!(
            *long.status.last().unwrap(),
            CapillaryChannelStatus::Trapped
        );
        let f_trapped = *long.fill.last().unwrap();
        assert!(f_trapped > 0.1 && f_trapped < 0.9);
        // A blocked channel: no further filling, ~1e-6 of the open flow.
        assert!(
            r.branches["long"].mdot.last().unwrap().abs()
                < 1e-5 * r.branches["short"].mdot[5].abs()
        );
        assert!(
            long.fill[long.fill.len() - 20..]
                .iter()
                .all(|f| *f == f_trapped)
        );
    }

    #[test]
    fn steady_solve_reports_the_instantaneous_flow_at_the_initial_fill_state() {
        let l = 0.01;
        let c = net(
            &[
                ("in", nd(false, Some(P0 + 300.0), Some(true))),
                ("out", nd(false, None, None)),
            ],
            &[(
                "c",
                "in",
                "out",
                cap(json!({ "length": l, "initialFill": 0.4 })),
            )],
            json!({ "mode": "steady" }),
        );
        assert_eq!(validate_network(&c), Vec::<String>::new());
        let r = solve_steady(&c, Default::default()).unwrap();
        assert!(r.converged);
        let s = 0.4 * l;
        let q = (300.0 + pc30()) / (rl() * s + rg() * (l - s));
        assert!((r.branches["c"].mdot / RHO - q).abs() < 0.5e-18);
        let snap = r.capillary.as_ref().unwrap();
        let b = &snap.branches["c"];
        assert_eq!(
            (b.fill, b.status, b.fill_end),
            (0.4, CapillaryChannelStatus::Filling, Some(ChannelEnd::From))
        );
        assert_eq!(snap.nodes.len(), 2);
        assert!(snap.nodes["in"].wet);
        assert!(!snap.nodes["out"].wet);
    }

    #[test]
    fn adaptive_stepping_agrees_with_the_washburn_reference() {
        let tf = t_fill();
        let r = solve(&net(
            &[
                ("in", nd(false, None, Some(true))),
                ("out", nd(false, None, None)),
            ],
            &[("c", "in", "out", cap(json!({ "length": L })))],
            json!({ "dt": tf / 100.0, "endTime": tf * 1.5, "timeStepping": "adaptive",
                "adaptive": { "dtMin": 1e-7, "dtMax": tf / 5.0, "relTol": 1e-3 } }),
        ));
        assert_washburn_track(&r, "c", L, tf, 0.0, 0.0);
        assert!((events(&r, Some(CapillaryEventKind::NodeWetted))[0].time - tf).abs() / tf < 1e-4);
        assert_eq!(fill_of(&r, "c").len(), r.times.len());
    }

    #[test]
    fn is_transactional_across_adaptive_candidates() {
        let c = net(
            &[
                ("in", nd(false, None, Some(true))),
                ("out", nd(false, None, None)),
            ],
            &[("c", "in", "out", cap(json!({ "length": 1e-4 })))],
            json!({}),
        );
        let mut ctx = build_solver_context(&c).unwrap();
        let mut state = create_initial_state(&ctx, &c).unwrap();
        state.mdots[0] = 1e-6; // generous flow: the front reaches the outlet
        let snap = snapshot_stateful_components(&ctx);
        let before =
            serde_json::to_string(&ctx.capillary.as_ref().unwrap().report(&ctx.branches)).unwrap();
        advance_stateful_components(&mut ctx, &state, 1.0, 1.0);
        assert!(ctx.capillary.as_ref().unwrap().report(&ctx.branches).nodes["out"].wet);
        assert!(!ctx.capillary.as_ref().unwrap().events.is_empty());
        restore_stateful_components(&mut ctx, &snap);
        assert_eq!(
            serde_json::to_string(&ctx.capillary.as_ref().unwrap().report(&ctx.branches)).unwrap(),
            before
        );
    }

    #[test]
    fn progress_snapshots_carry_capillary_histories_aligned_with_their_times() {
        let c = net(
            &[
                ("in", nd(false, None, Some(true))),
                ("out", nd(false, None, None)),
            ],
            &[("c", "in", "out", cap(json!({})))],
            json!({ "dt": 1e-3, "endTime": 0.05 }),
        );
        let mut partials: Vec<TransientResult> = Vec::new();
        solve_transient(
            &c,
            TransientOptions {
                progress_interval: Some(7),
                on_progress: Some(Box::new(|p| partials.push(p.partial.clone()))),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(partials.len() > 2);
        for p in &partials {
            let cp = p.capillary.as_ref().unwrap();
            assert_eq!(cp.branches["c"].fill.len(), p.times.len());
            assert_eq!(cp.nodes["out"].wet.len(), p.times.len());
            for e in &cp.events {
                assert!(e.time <= *p.times.last().unwrap());
            }
        }
    }

    #[test]
    fn gives_the_solver_an_analytic_jacobian_that_matches_finite_differences() {
        // Rect feed into an internal junction with a filling channel, a pinned
        // stop valve and a dry vent channel: every capillary status that enters
        // a momentum row, at microfluidic flow magnitudes.
        let c = net(
            &[
                ("res", nd(false, Some(P0 + 800.0), None)),
                ("J", nd(true, None, None)),
                ("K", nd(true, None, None)),
                ("vent", nd(false, None, None)),
            ],
            &[
                (
                    "feed",
                    "res",
                    "J",
                    json!({ "type": "rectChannel", "width": 60e-6, "height": 30e-6, "length": 0.01 }),
                ),
                ("fill", "J", "K", cap(json!({ "initialFill": 0.4 }))),
                (
                    "valve",
                    "J",
                    "K",
                    cap(json!({ "contactAngle": 80, "initialFill": 1, "stopValve": {} })),
                ),
                ("gas", "K", "vent", cap(json!({}))),
            ],
            json!({}),
        );
        assert_eq!(validate_network(&c), Vec::<String>::new());
        let ctx = build_solver_context(&c).unwrap();
        let caps = ctx
            .capillary
            .as_ref()
            .unwrap()
            .report(&ctx.branches)
            .branches;
        assert_eq!(
            [
                caps["fill"].status,
                caps["valve"].status,
                caps["gas"].status
            ],
            [
                CapillaryChannelStatus::Filling,
                CapillaryChannelStatus::PinnedOutlet,
                CapillaryChannelStatus::Dry
            ]
        );
        let mut state = create_initial_state(&ctx, &c).unwrap();
        state.node_p[ctx.node_index["J"]] = P0 + 400.0;
        state.node_p[ctx.node_index["K"]] = P0 + 50.0;
        state.mdots[..4].copy_from_slice(&[3e-9, 2e-9, 1e-15, 2e-9]);
        let p = probe_jacobians(&ctx, &state, ProbeOptions::default(), None).unwrap();
        for i in 0..p.hybrid.len() {
            let scale = p.hybrid[i]
                .iter()
                .chain(p.fd[i].iter())
                .map(|v| v.abs())
                .fold(0.0, f64::max);
            for k in 0..p.hybrid.len() {
                assert!(
                    (p.hybrid[i][k] - p.fd[i][k]).abs() <= 1e-6 * scale,
                    "J[{i}][{k}]"
                );
            }
        }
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
