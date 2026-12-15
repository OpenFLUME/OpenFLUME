//! Port of `src/ui/tests/lh2StorageTank.test.ts`: SINDA/FLUINT Sample Problem F,
//! the no-vent fill of an LH2 storage tank (`examples/lh2-tank-no-vent-fill.fn`).
//!
//! The example emulates FLUINT's twinned tanks and moveable ties with
//! registers, logic rules and register controllers.  These tests pin the
//! emulation against the deck's own 15-minute fill results and guard the two
//! numerical properties it depends on (exact tank volume constraint, no
//! step-to-step ullage oscillation).  `toBeCloseTo(1, n)` is |x − 1| < 10⁻ⁿ/2.

use openflume_core::math::DetMath;

mod support;

use std::sync::OnceLock;

use openflume_core::schema::TransientResult;
use openflume_core::validate::validate_network;
use support::models::example;
use support::solve::transient;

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
    R.get_or_init(|| transient(&example("lh2-tank-no-vent-fill")))
}

fn close(a: f64, e: f64, digits: i32) -> bool {
    (a - e).abs() < 10f64.dpowi(-digits) / 2.0
}

#[test]
fn validates_with_zero_errors() {
    assert_eq!(
        validate_network(&example("lh2-tank-no-vent-fill")),
        Vec::<String>::new()
    );
}

#[test]
fn converges_over_the_15_min_fill() {
    let r = result();
    assert!(r.converged);
    assert!(close(*r.times.last().unwrap(), 900.0, 6));
}

#[test]
fn matches_the_deck_fill_table_at_15_min() {
    let g = result().final_registers.as_ref().unwrap();
    let pct = |a: f64, b: f64| format!("{:.2} %", (a - b) / b * 100.0);
    println!(
        "Sample F at 15 min: fill {:.3} vs {} ({}); P {:.2} vs {:.3} psia ({}); T_V {:.2} vs {:.3} R ({}); T_L {:.2} vs {:.3} R ({}); TVS {:.4} vs {:.4} lbm/hr ({})",
        g["fillFrac"],
        FILL_FRACTION,
        pct(g["fillFrac"], FILL_FRACTION),
        g["Ptank"] / PSI,
        PRESSURE / PSI,
        pct(g["Ptank"], PRESSURE),
        g["TV"] / RANK,
        VAPOR_TEMP / RANK,
        pct(g["TV"], VAPOR_TEMP),
        g["TL"] / RANK,
        LIQUID_TEMP / RANK,
        pct(g["TL"], LIQUID_TEMP),
        g["mdotTvs"] / LBM_HR,
        TVS_FLOW / LBM_HR,
        pct(g["mdotTvs"], TVS_FLOW),
    );
    assert!(close(g["fillFrac"] / FILL_FRACTION, 1.0, 1));
    assert!(close(g["Ptank"] / PRESSURE, 1.0, 2));
    assert!(close(g["TV"] / VAPOR_TEMP, 1.0, 1));
    assert!(close(g["TL"] / LIQUID_TEMP, 1.0, 1));
    assert!(close(g["mdotTvs"] / TVS_FLOW, 1.0, 1));
}

#[test]
fn raises_tank_pressure_toward_the_source_rather_than_collapsing_it() {
    // An equilibrium tank fed subcooled liquid would condense its ullage and
    // LOSE pressure; the twinned-tank emulation must not.
    let p = &result().nodes["tankVap"].pressure;
    assert!(p.last().unwrap() > &p[0]);
    for i in 1..p.len() {
        assert!(p[i] >= p[i - 1] * 0.999, "step {i}");
    }
}

#[test]
fn holds_the_tank_volume_constraint_exactly() {
    let g = result().final_registers.as_ref().unwrap();
    assert!(((g["VL"] + g["VV"] - g["V_tank"]) / g["V_tank"]).abs() < 1e-9);
    // ...and the pressure relaxation has driven the density-derived ullage
    // volume onto the constrained one.
    assert!(((g["VVrho"] - g["VV"]) / g["VV"]).abs() < 0.05);
}

#[test]
fn keeps_the_ullage_free_of_step_to_step_oscillation() {
    // The vapor volume used to come from mV/rhoV, which closes a lagged loop
    // through the vapor's own temperature and locks into a period-2 limit
    // cycle of several kelvin.  Successive differences must not alternate in
    // sign over a long run.
    let tv = &result().nodes["tankVap"].temperature;
    let mut alternations = 0usize;
    for i in 2..tv.len() {
        let a = tv[i] - tv[i - 1];
        let b = tv[i - 1] - tv[i - 2];
        if a * b < 0.0 {
            alternations += 1;
        }
    }
    assert!((alternations as f64) / (tv.len() as f64) < 0.1);
}

#[test]
fn superheats_the_ullage_without_letting_it_run_away() {
    // Free vapor temperature produces the deck's pressure rise, but the
    // condensing wall film has to bound the superheat: the deck ends the fill
    // within ~1 R of saturation.
    let g = result().final_registers.as_ref().unwrap();
    assert!(g["TV"] >= g["Tsat"]);
    assert!(g["TV"] - g["Tsat"] < 2.0);
}
