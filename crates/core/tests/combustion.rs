//! Thermochemistry model unit tests — port of the model-level blocks
//! ("createCombustionModel (ceaTable)" and "lookupChamberT0Dual
//! derivatives") of `src/ui/tests/reactingJunction.test.ts`, plus table
//! integrity checks. The junction validation and the thruster / transient
//! integration blocks belong to the `validate` / `solver` / `transient` ports
//! (listed in PORTING.md).

use indexmap::IndexMap;
use openflume_core::combustion::cea_tables::{LOX_CH4, LOX_RP1, N_OF, N_PC};
use openflume_core::combustion::{
    CEA_PROVENANCE, CombustionError, CombustionModel, CombustionPropellants, combustion_gas_bounds,
    create_combustion_model, list_combustion_propellants, lookup_chamber_t0_dual,
    lookup_combustion_gas,
};
use openflume_core::constants::R_UNIVERSAL;
use openflume_core::dual::{Dual, constant};
use openflume_core::schema::JunctionModelConfig;

const RP1: CombustionPropellants = CombustionPropellants::LoxRp1;

fn mdots(ox: f64, fuel: f64) -> IndexMap<String, f64> {
    let mut m = IndexMap::new();
    m.insert("oxidizer".to_string(), ox);
    m.insert("fuel".to_string(), fuel);
    m
}

fn model() -> Box<dyn CombustionModel> {
    create_combustion_model(&JunctionModelConfig::CeaTable {
        propellants: RP1,
        efficiency: None,
    })
}

fn close_to(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.powi(-digits) / 2.0,
        "{a} not close to {b} (digits {digits})"
    );
}

mod create_combustion_model_cea_table {
    use super::*;

    #[test]
    fn requires_the_oxidizer_and_fuel_roles() {
        let m = model();
        let mut roles: Vec<&str> = m.required_roles().to_vec();
        roles.sort();
        assert_eq!(roles, ["fuel", "oxidizer"]);
    }

    #[test]
    fn returns_a_plausible_lox_rp1_chamber_state_at_nominal_conditions() {
        let ev = model().evaluate(1e6, &mdots(2.6, 1.0)).unwrap();
        assert!(!ev.clamped_pc);
        assert!(!ev.clamped_of);
        close_to(ev.of.unwrap(), 2.6, 10);
        let gas = ev.gas;
        // Chamber equilibrium near stoichiometric LOX/RP-1 at 10 bar.
        assert!(gas.t0 > 3200.0 && gas.t0 < 3600.0);
        assert!(gas.gamma > 1.08 && gas.gamma < 1.25);
        assert!(gas.cstar > 1600.0 && gas.cstar < 1900.0);
        // Self-consistency contract: cp = gamma/(gamma-1) * R exactly.
        close_to(gas.cp, (gas.gamma / (gas.gamma - 1.0)) * gas.r, 8);
        // R = R_universal / mw.
        assert_eq!(gas.r, R_UNIVERSAL / gas.mw);
    }

    #[test]
    fn flags_clamped_lookups_instead_of_extrapolating() {
        let m = model();
        let bounds = combustion_gas_bounds(RP1);
        let low_pc = m
            .evaluate(bounds.pc_min_pa / 10.0, &mdots(2.6, 1.0))
            .unwrap();
        assert!(low_pc.clamped_pc);
        let rich_of = m.evaluate(1e6, &mdots(bounds.of_min / 2.0, 1.0)).unwrap();
        assert!(rich_of.clamped_of);
        // Clamped states still return the edge state, usable mid-iteration.
        assert!(low_pc.gas.t0.is_finite());
        assert!(rich_of.gas.t0.is_finite());
    }

    #[test]
    fn survives_degenerate_mid_iteration_mass_flows_floored_not_thrown() {
        let m = model();
        for (ox, fuel) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            let r = m.evaluate(1e6, &mdots(ox, fuel)).unwrap();
            assert!(r.gas.t0.is_finite());
            assert!(r.gas.t0 > 0.0);
        }
        // A missing role counts as zero flow.
        assert!(m.evaluate(1e6, &IndexMap::new()).unwrap().gas.t0 > 0.0);
        // Non-positive pressure is floored at 1 Pa (and flagged as clamped).
        let r = m.evaluate(-5.0, &mdots(2.6, 1.0)).unwrap();
        assert!(r.clamped_pc);
    }

    #[test]
    fn nan_pressure_is_reported_not_repaired() {
        let e = model().evaluate(f64::NAN, &mdots(2.6, 1.0)).unwrap_err();
        assert!(matches!(e, CombustionError::InvalidPressure(p) if p.is_nan()));
    }

    #[test]
    fn chamber_t0_dual_primal_equals_evaluate_gas_t0() {
        let m = model();
        for (pc, ox, fuel) in [(1e6, 2.6, 1.0), (5e5, 1.8, 1.0), (8e6, 3.4, 1.0)] {
            let scalar = m.evaluate(pc, &mdots(ox, fuel)).unwrap().gas.t0;
            let mut dm: IndexMap<String, Dual> = IndexMap::new();
            dm.insert("oxidizer".into(), constant(ox));
            dm.insert("fuel".into(), constant(fuel));
            let dual = m.chamber_t0_dual(constant(pc), &dm);
            assert_eq!(dual.v, scalar);
        }
    }
}

mod lookup_chamber_t0_dual_derivatives {
    use super::*;

    // Strictly inside a table cell (Pc grid is log-spaced from 2e5, O/F grid
    // has 0.125 spacing from 1.0) so central differences never cross a grid
    // line: bilinear interpolation is smooth there and dual must match FD.
    const PC: f64 = 1.0e6;
    const OF: f64 = 2.55;

    fn t0(pc: f64, of: f64) -> f64 {
        lookup_combustion_gas(RP1, pc, of).unwrap().state.t0
    }

    #[test]
    fn d_t0_d_pc_matches_central_finite_differences_inside_a_cell() {
        let h = 50.0; // Pa — far smaller than the cell width (~2.5e5 Pa)
        let fd = (t0(PC + h, OF) - t0(PC - h, OF)) / (2.0 * h);
        let dual = lookup_chamber_t0_dual(RP1, Dual::new(PC, 1.0), constant(OF));
        close_to(dual.d, fd, 10);
    }

    #[test]
    fn d_t0_d_of_matches_central_finite_differences_inside_a_cell() {
        let h = 1e-5;
        let fd = (t0(PC, OF + h) - t0(PC, OF - h)) / (2.0 * h);
        let dual = lookup_chamber_t0_dual(RP1, constant(PC), Dual::new(OF, 1.0));
        close_to(dual.d, fd, 6);
    }

    #[test]
    fn clamped_lookups_carry_zero_derivative_in_the_clamped_direction() {
        let bounds = combustion_gas_bounds(RP1);
        let below = lookup_chamber_t0_dual(RP1, constant(PC), Dual::new(bounds.of_min / 2.0, 1.0));
        assert_eq!(below.d, 0.0);
        let above =
            lookup_chamber_t0_dual(RP1, Dual::new(bounds.pc_max_pa * 2.0, 1.0), constant(OF));
        assert_eq!(above.d, 0.0);
    }

    #[test]
    fn scalar_instantiation_is_bit_identical_to_the_table_lookup() {
        use openflume_core::combustion::lookup_chamber_t0;
        for (pc, of) in [
            (1e6, 2.55),
            (3.3e5, 1.07),
            (2e7, 4.99),
            (1e4, 0.5),
            (5e7, 9.0),
        ] {
            assert_eq!(
                lookup_chamber_t0(RP1, pc, of),
                t0(pc, of),
                "pc={pc} of={of}"
            );
        }
    }
}

mod table_integrity_and_lookup_errors {
    use super::*;

    #[test]
    fn grids_are_strictly_increasing_and_values_physical() {
        for t in [&LOX_RP1, &LOX_CH4] {
            assert!(t.pc_grid_pa.windows(2).all(|w| w[0] < w[1]));
            assert!(t.of_grid.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(t.pc_grid_pa.len(), N_PC);
            assert_eq!(t.of_grid.len(), N_OF);
            for i in 0..N_PC {
                for j in 0..N_OF {
                    assert!(t.t0[i][j] > 1000.0 && t.t0[i][j] < 4500.0);
                    assert!(t.mw[i][j] > 0.005 && t.mw[i][j] < 0.06);
                    assert!(t.gamma_s[i][j] > 1.0 && t.gamma_s[i][j] < 1.5);
                    assert!(t.mu_pa_s[i][j] > 0.0);
                    assert!(t.cstar[i][j] > 1000.0);
                }
            }
        }
    }

    #[test]
    fn bounds_and_propellant_list() {
        assert_eq!(
            list_combustion_propellants(),
            vec![CombustionPropellants::LoxRp1, CombustionPropellants::LoxCh4]
        );
        let b = combustion_gas_bounds(RP1);
        assert_eq!(
            (b.pc_min_pa, b.pc_max_pa, b.of_min, b.of_max),
            (200000.0, 30000000.0, 1.0, 5.0)
        );
        assert_eq!(CEA_PROVENANCE.cea_version, "3.3.2");
        assert_eq!(CEA_PROVENANCE.generated_by, "scripts/build-cea-tables.py");
    }

    #[test]
    fn grid_points_are_reproduced_exactly_and_unclamped() {
        let t = &LOX_CH4;
        let r = lookup_combustion_gas(CombustionPropellants::LoxCh4, t.pc_grid_pa[7], t.of_grid[9])
            .unwrap();
        assert!(!r.clamped_pc && !r.clamped_of);
        // ln/exp round trip: the interpolation fraction lands on the node to
        // within a few ulp.
        assert!((r.state.t0 - t.t0[7][9]).abs() <= 1e-9 * t.t0[7][9]);
    }

    #[test]
    fn invalid_requests_error_with_the_typescript_messages() {
        let e = lookup_combustion_gas(RP1, 0.0, 2.0).unwrap_err();
        assert_eq!(
            e.to_string(),
            "lookupCombustionGas: pcPa must be a positive finite number, got 0"
        );
        let e = lookup_combustion_gas(RP1, f64::INFINITY, 2.0).unwrap_err();
        assert_eq!(
            e.to_string(),
            "lookupCombustionGas: pcPa must be a positive finite number, got Infinity"
        );
        let e = lookup_combustion_gas(RP1, 1e6, -1.0).unwrap_err();
        assert_eq!(
            e.to_string(),
            "lookupCombustionGas: O/F must be a positive finite number, got -1"
        );
        let e = lookup_combustion_gas(RP1, 1e6, f64::NAN).unwrap_err();
        assert_eq!(
            e.to_string(),
            "lookupCombustionGas: O/F must be a positive finite number, got NaN"
        );
    }
}

mod pending_blocks {
    #[test]
    #[ignore = "pending: validate port"]
    fn junction_validation_block() {
        // TS "junction validation" (10 cases): minimal junction network,
        // transient volume requirement, kineticEnergy, boundary junction node,
        // inlet endpoint, required roles, unknown propellants, efficiency
        // range, named idealGas product fluid, product-stream branch, unlike
        // fluids on a non-inlet branch.
        unimplemented!("re-enable when `validate` lands");
    }

    #[test]
    #[ignore = "pending: solver + transient + fluids port"]
    fn lox_rp1_thruster_and_transient_reacting_junction_blocks() {
        // TS "LOX/RP-1 thruster with reacting junction" (3 cases) and
        // "Transient reacting junction" (2 cases) of reactingJunction.test.ts.
        unimplemented!("re-enable when `solver` lands");
    }
}
