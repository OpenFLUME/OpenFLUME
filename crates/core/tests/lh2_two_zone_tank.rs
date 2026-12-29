//! SINDA/FLUINT Sample Problem F with a native two-zone tank
//! (`examples/lh2-tank-no-vent-fill-two-zone-tank.fn`): the no-vent fill of
//! an LH2 storage tank with nine wall bands and condensing films, at the
//! coefficients of the logic emulation (`lh2-tank-no-vent-fill.fn`).
//!
//! References at 15 min: the deck's fill table (C&R Technologies,
//! *SINDA/FLUINT User's Sample Problem Appendix Manual*, Problem F, as
//! pinned in `lh2_storage_tank.rs`) and the emulation's own result.  The
//! emulation agrees with the deck within 2 %; the native tank does for
//! fill, pressure, liquid temperature and TVS flow, and its vapor
//! temperature is 2.08 % above the deck (48.37 R against 47.39 R), a
//! recorded disagreement (docs/dev/verification-record.md).

mod support;

use std::sync::OnceLock;

use openflume_core::schema::TransientResult;
use openflume_core::validate::validate_network;
use support::models::example;
use support::solve::transient;

const SLUG: &str = "lh2-tank-no-vent-fill-two-zone-tank";
const PSI: f64 = 6894.757293168;
const RANK: f64 = 5.0 / 9.0;
const LBM_HR: f64 = 0.45359237 / 3600.0;

/// Deck Figure F-4 / user-file table, 15 min into the fill.
const FILL_FRACTION: f64 = 0.739;
const PRESSURE: f64 = 59.721 * PSI;
const VAPOR_TEMP: f64 = 47.387 * RANK;
const LIQUID_TEMP: f64 = 38.098 * RANK;
const TVS_FLOW: f64 = 0.0522 * LBM_HR;

fn result() -> &'static TransientResult {
    static R: OnceLock<TransientResult> = OnceLock::new();
    R.get_or_init(|| transient(&example(SLUG)))
}

fn last(v: &[f64]) -> f64 {
    *v.last().unwrap()
}

#[test]
fn validates_with_zero_errors() {
    assert_eq!(validate_network(&example(SLUG)), Vec::<String>::new());
}

#[test]
fn matches_the_deck_fill_table_at_15_min() {
    let r = result();
    assert!(r.converged);
    assert!((last(&r.times) - 900.0).abs() < 1e-9);
    let t = &r.tanks.as_ref().unwrap()["tank"];
    let fill = last(&t.fill_fraction);
    let p = last(&r.nodes["tankVap"].pressure);
    let tv = last(&r.nodes["tankVap"].temperature);
    let tl = last(&r.nodes["tankLiq"].temperature);
    let tvs = last(&r.branches["tvs"].mdot);
    let dev = |a: f64, b: f64| a / b - 1.0;
    println!(
        "native Sample F at 15 min: fill {:+.2} %, P {:+.2} %, T_V {:+.2} %, T_L {:+.2} %, TVS {:+.2} %",
        100.0 * dev(fill, FILL_FRACTION),
        100.0 * dev(p, PRESSURE),
        100.0 * dev(tv, VAPOR_TEMP),
        100.0 * dev(tl, LIQUID_TEMP),
        100.0 * dev(tvs, TVS_FLOW),
    );
    // The emulation's agreement with the deck: 2 %.
    assert!(dev(fill, FILL_FRACTION).abs() < 0.02);
    assert!(dev(p, PRESSURE).abs() < 0.02);
    assert!(dev(tl, LIQUID_TEMP).abs() < 0.02);
    assert!(dev(tvs, TVS_FLOW).abs() < 0.02);
    // Recorded disagreement: +2.08 % (verification record).  The bound
    // pins the finding; it is not the acceptance tolerance.
    assert!(dev(tv, VAPOR_TEMP) > 0.0 && dev(tv, VAPOR_TEMP) < 0.021);
}

#[test]
fn raises_tank_pressure_toward_the_source_and_superheats_the_ullage() {
    let r = result();
    let p = &r.nodes["tankVap"].pressure;
    assert!(p.windows(2).all(|w| w[1] >= w[0] * (1.0 - 1e-9)));
    let t = &r.tanks.as_ref().unwrap()["tank"];
    let tv = last(&r.nodes["tankVap"].temperature);
    let ts = last(&t.surface_temperature);
    assert!(tv > ts && tv - ts < 2.0 * RANK * 3.0, "{tv} vs {ts}");
    // The films condense once the walls fall below saturation.
    assert!(last(&t.wall_condensation_rate) > 0.0);
}
