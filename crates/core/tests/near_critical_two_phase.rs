//! Port of `nearCriticalTwoPhase.test.ts`: near-critical two-phase regime.
//! As P → Pc⁻ the saturation dome degenerates (h_g − h_f → 0) and the HEM
//! mixture quality/derivative divisions would diverge without the `dhfg` clamp
//! in `RealFluid` (`two_phase_derivs` / `state_ph`'s dome branch).  These tests
//! drive `state_ph` and `derivatives_ph` at mid-dome enthalpies for pressures
//! approaching Pc from below and assert every published number stays finite —
//! huge derivative magnitudes are acceptable (the Newton globalization handles
//! them), NaN/∞ in the Jacobian is not.

use openflume_core::fluids::{FluidModel, RealFluid, RealFluidApi};

// The three fluids of the TypeScript suite (Nitrogen, Water, Hydrogen), one test
// each.  Fractions of Pc to probe from below.  The closest points are where the dome
// gap is smallest that the saturation routines still resolve.
const P_FRACTIONS: [f64; 4] = [0.9, 0.99, 0.999, 0.9999];

fn check(name: &str) {
    let fluid = RealFluid::new(name).unwrap();
    let pc = fluid.critical_pressure();
    let mut probed = 0;
    for frac in P_FRACTIONS {
        let p = frac * pc;
        // The saturation routines can refuse extremely close to Pc; the clamp
        // only matters for pressures they do resolve.
        let Ok(sat) = fluid.saturation_properties(p) else {
            continue;
        };
        probed += 1;
        for x in [0.01, 0.5, 0.99] {
            let h = sat.hf + x * (sat.hg - sat.hf);
            let st = fluid.state_ph(p, h).unwrap();
            let ctx = format!("{name} at {frac}·Pc, x={x}");
            assert!(st.t.is_finite(), "{ctx}: T");
            assert!(st.rho.is_finite(), "{ctx}: rho");
            assert!(st.rho > 0.0);
            if let Some(q) = st.quality {
                assert!(q.is_finite());
            }
            let d = fluid.derivatives_ph(p, h).unwrap();
            assert!(d.drho_dp_h.is_finite(), "{ctx}: drhodP_h");
            assert!(d.drho_dh_p.is_finite(), "{ctx}: drhodh_P");
            assert!(d.dt_dp_h.is_finite(), "{ctx}: dTdP_h");
            assert!(d.dt_dh_p.is_finite(), "{ctx}: dTdh_P");
        }
    }
    // The suite is vacuous if every near-critical pressure were refused — at
    // least the 0.9·Pc and 0.99·Pc points must resolve.
    assert!(probed >= 2, "{name}: only {probed} pressures resolved");
}

#[test]
fn nitrogen_p_to_pc_minus_mid_dome() {
    check("Nitrogen");
}

#[test]
fn water_p_to_pc_minus_mid_dome() {
    check("Water");
}

#[test]
fn hydrogen_p_to_pc_minus_mid_dome() {
    check("Hydrogen");
}
