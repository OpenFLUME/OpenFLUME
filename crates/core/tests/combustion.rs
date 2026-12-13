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

/// Port of the `junction validation` block of `src/ui/tests/reactingJunction.test.ts`.
mod junction_validation {
    use openflume_core::config::{decode_and_validate_network, decode_network_config};
    use serde_json::{Value, json};

    /// Minimal valid junction network: two feed tanks, two injector orifices
    /// meeting at a chamber (the junction), one product branch to an exhaust
    /// boundary.  The lox/fuel inlets connect unlike fluids to the gas node —
    /// legal ONLY because they are declared junction inlets.
    fn mini_junction_network() -> Value {
        let gas = json!({ "model": "idealGas", "params": { "R": 363.6, "gamma": 1.127, "mu": 0.000106, "cp": 3236 } });
        json!({
            "meta": { "name": "mini junction", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200,
                          "relaxation": 0.9, "kineticEnergy": true },
            "fluid": gas,
            "fluids": {
                "gas": gas,
                "lox": { "model": "incompressible", "params": { "rho": 1141, "mu": 0.000195, "cp": 1700 } },
                "rp1": { "model": "incompressible", "params": { "rho": 810, "mu": 0.0017, "cp": 2000 } },
            },
            "junctions": [{
                "id": "jn", "node": "chamber",
                "inlets": [{ "branch": "oxIn", "role": "oxidizer" }, { "branch": "fuelIn", "role": "fuel" }],
                "model": { "type": "ceaTable", "propellants": "lox-rp1", "efficiency": 0.94 },
                "productFluid": "gas",
            }],
            "nodes": [
                { "id": "loxTank", "type": "boundary", "x": 0, "y": 0, "pressure": 1.3e6, "temperature": 90, "fluid": "lox" },
                { "id": "fuelTank", "type": "boundary", "x": 0, "y": 100, "pressure": 1.3e6, "temperature": 300, "fluid": "rp1" },
                { "id": "chamber", "type": "internal", "x": 100, "y": 50, "pressure": 1e6, "temperature": 3200, "fluid": "gas" },
                { "id": "exhaust", "type": "boundary", "x": 200, "y": 50, "pressure": 1e5, "temperature": 2000, "fluid": "gas" },
            ],
            "branches": [
                { "id": "oxIn", "from": "loxTank", "to": "chamber", "component": { "type": "orifice", "area": 3.2e-5, "cd": 0.65 } },
                { "id": "fuelIn", "from": "fuelTank", "to": "chamber", "component": { "type": "orifice", "area": 1.5e-5, "cd": 0.65 } },
                { "id": "out", "from": "chamber", "to": "exhaust",
                  "component": { "type": "pipe", "length": 0.1, "diameter": 0.02, "roughness": 0, "frictionFactor": 0.02 } },
            ],
        })
    }

    fn validation_errors(mutate: impl FnOnce(&mut Value)) -> Vec<String> {
        let mut cfg = mini_junction_network();
        mutate(&mut cfg);
        decode_and_validate_network(&cfg).unwrap().errors
    }

    fn joined(errors: &[String]) -> String {
        errors.join("\n")
    }

    #[test]
    fn accepts_the_minimal_junction_network_incl_unlike_fluid_inlets() {
        assert_eq!(validation_errors(|_| {}), Vec::<String>::new());
    }

    #[test]
    fn accepts_transient_mode_when_every_internal_node_carries_a_volume() {
        // The chamber's ordinary MASS row picks up a real d(ρV)/dt storage
        // term like any other internal node (hence the generic volume
        // requirement), while the junction's ENERGY row stays the same
        // quasi-steady CEA closure as steady.
        let errors = validation_errors(|cfg| {
            cfg["settings"]["mode"] = json!("transient");
            cfg["settings"]["dt"] = json!(0.01);
            cfg["settings"]["endTime"] = json!(0.1);
            cfg["nodes"][2]["volume"] = json!(1e-4);
        });
        assert_eq!(errors, Vec::<String>::new());
    }

    #[test]
    fn requires_kinetic_energy_the_coupled_enthalpy_system() {
        let errors = validation_errors(|cfg| {
            cfg["settings"]
                .as_object_mut()
                .unwrap()
                .remove("kineticEnergy");
        });
        assert!(joined(&errors).contains("require settings.kineticEnergy"));
    }

    #[test]
    fn rejects_a_boundary_junction_node() {
        let errors = validation_errors(|cfg| cfg["junctions"][0]["node"] = json!("exhaust"));
        assert!(joined(&errors).contains("must be internal"));
    }

    #[test]
    fn rejects_an_inlet_branch_that_does_not_end_at_the_junction_node() {
        let errors = validation_errors(|cfg| {
            // Reverse the ox inlet: chamber -> loxTank.
            cfg["branches"][0]["from"] = json!("chamber");
            cfg["branches"][0]["to"] = json!("loxTank");
        });
        assert!(joined(&errors).contains("must END at the junction node"));
    }

    #[test]
    fn requires_every_role_the_model_consumes() {
        let errors = validation_errors(|cfg| {
            cfg["junctions"][0]["inlets"] = json!([{ "branch": "oxIn", "role": "oxidizer" }]);
        });
        assert!(joined(&errors).contains("requires an inlet with role \"fuel\""));
    }

    #[test]
    fn rejects_unknown_propellants_at_the_decode_boundary() {
        // `model.propellants` is a closed enum here, so the TypeScript
        // validation message ("model.propellants must be one of") becomes a
        // decode error naming the allowed values.
        let mut cfg = mini_junction_network();
        cfg["junctions"][0]["model"]["propellants"] = json!("unobtainium");
        let err = decode_network_config(&cfg).unwrap_err();
        assert!(err.message.contains("lox-rp1"), "{}", err.message);
    }

    #[test]
    fn rejects_an_out_of_range_efficiency() {
        let errors =
            validation_errors(|cfg| cfg["junctions"][0]["model"]["efficiency"] = json!(1.5));
        assert!(joined(&errors).contains("efficiency must be a finite number"));
    }

    #[test]
    fn requires_the_product_fluid_to_be_a_named_ideal_gas_entry() {
        let errors = validation_errors(|cfg| {
            cfg["fluids"]["gas"] = json!({
                "model": "incompressible",
                "params": { "rho": 1, "mu": 1e-5, "cp": 1000 },
            });
        });
        assert!(joined(&errors).contains("model must be \"idealGas\""));
    }

    #[test]
    fn requires_a_product_stream_branch_besides_the_inlets() {
        let errors = validation_errors(|cfg| {
            cfg["branches"]
                .as_array_mut()
                .unwrap()
                .retain(|b| b["id"] != "out");
            cfg["nodes"]
                .as_array_mut()
                .unwrap()
                .retain(|n| n["id"] != "exhaust");
        });
        assert!(joined(&errors).contains("no product-stream branch"));
    }

    #[test]
    fn still_rejects_unlike_fluids_on_a_non_inlet_branch() {
        let errors = validation_errors(|cfg| {
            // "out" connects gas -> gas; retarget it at the RP-1 tank.
            cfg["branches"][2]["to"] = json!("fuelTank");
            cfg["nodes"]
                .as_array_mut()
                .unwrap()
                .retain(|n| n["id"] != "exhaust");
        });
        assert!(!errors.is_empty());
    }
}

mod pending_blocks {
    #[test]
    #[ignore = "pending: solver + transient + fluids port"]
    fn lox_rp1_thruster_and_transient_reacting_junction_blocks() {
        // TS "LOX/RP-1 thruster with reacting junction" (3 cases) and
        // "Transient reacting junction" (2 cases) of reactingJunction.test.ts.
        unimplemented!("re-enable when `solver` lands");
    }
}
