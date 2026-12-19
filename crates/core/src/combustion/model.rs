//! Thermochemistry closure of a reacting junction (`JunctionModelConfig`):
//! given the junction (chamber) pressure and the per-role reactant mass
//! flows, produce the adiabatic product-gas state.
//!
//! The interface is deliberately stream-generic — roles are strings, mass
//! flows arrive as a per-role map — so future engine types (jet burners,
//! afterburners, ramjets) can add models without touching the solver. The
//! one v1 implementation is the NASA CEA chamber-equilibrium table
//! (`ceaTable`), which maps roles {oxidizer, fuel} to the tabulated
//! (Pc, O/F) axes via O/F = ṁ_ox/ṁ_fuel.
//!
//! KNOWN v1 LIMITATION (interface slot reserved): reactant inlet ENTHALPY is
//! not yet an input. The committed CEA tables assume standard-state
//! propellant injection, which is the rocket convention; air-breathing
//! burners need product state as a function of the (widely varying) air
//! inlet enthalpy, i.e. a table dimension and an extra argument here.
//!
//! Solver contract (`solver::kernel`):
//!   - `evaluate` is called on the scalar residual path and by the outer
//!     Picard property-lag update (`solver::step`) — it must be cheap
//!     (table interpolation, no allocation-heavy work) and total (floor/clamp
//!     mid-iteration garbage rather than fail; only a NaN/infinite pressure or
//!     mixture ratio, which no floor can repair, is reported as an error).
//!   - `chamber_t0_dual` is the dual-number mirror of `evaluate(...).gas.t0`
//!     for the hybrid Jacobian: same primal value, derivatives chained from
//!     the seeded pressure/mass-flow duals.

use indexmap::IndexMap;

use super::combustion_gas::{CombustionError, lookup_chamber_t0_dual, lookup_combustion_gas};
use crate::dual::{Dual, abs, constant, div, max};
use crate::js_compat::js_max;
use crate::schema::{CombustionGasState, CombustionPropellants, JunctionModelConfig};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombustionProductEvaluation {
    /// Adiabatic product state: T0, mw, R, gamma, cp, mu, cstar.
    pub gas: CombustionGasState,
    /// True when the requested pressure fell outside the model's tabulated
    /// range and was clamped to the nearest edge.
    pub clamped_pc: bool,
    /// True when the requested mixture ratio fell outside the tabulated
    /// range and was clamped to the nearest edge.
    pub clamped_of: bool,
    /// Oxidizer/fuel mass ratio actually used — reporting convenience for
    /// models with those roles; `None` otherwise.
    pub of: Option<f64>,
}

pub trait CombustionModel: Send + Sync {
    /// Roles the junction's inlets must cover (≥ 1 inlet branch each).
    fn required_roles(&self) -> &[&'static str];
    /// Adiabatic product state at (pressure, per-role inlet mass flows).
    /// Mass flows are already summed per role and non-negative.
    fn evaluate(
        &self,
        p_pa: f64,
        mdot_by_role: &IndexMap<String, f64>,
    ) -> Result<CombustionProductEvaluation, CombustionError>;
    /// Adiabatic chamber temperature T0 \[K\], derivatives chained from the
    /// seeded (pressure, mass-flow) duals. Primal value must equal
    /// `evaluate(...).gas.t0` at the same arguments.
    fn chamber_t0_dual(&self, p_pa: Dual, mdot_by_role: &IndexMap<String, Dual>) -> Dual;
}

/// Floors keeping the lookup well-posed for a mid-iteration, not-yet-
/// physical iterate; they never affect a converged result.
const PC_FLOOR_PA: f64 = 1.0;
const MDOT_FLOOR_KG_S: f64 = 1e-12;
const OF_FLOOR: f64 = 1e-6;

struct CeaTableModel {
    propellants: CombustionPropellants,
}

impl CombustionModel for CeaTableModel {
    fn required_roles(&self) -> &[&'static str] {
        &["oxidizer", "fuel"]
    }

    fn evaluate(
        &self,
        p_pa: f64,
        mdot_by_role: &IndexMap<String, f64>,
    ) -> Result<CombustionProductEvaluation, CombustionError> {
        let mdot_ox = mdot_by_role.get("oxidizer").copied().unwrap_or(0.0);
        let mdot_fuel = mdot_by_role.get("fuel").copied().unwrap_or(0.0);
        let of = js_max(mdot_ox / js_max(mdot_fuel, MDOT_FLOOR_KG_S), OF_FLOOR);
        let pc_safe = js_max(p_pa, PC_FLOOR_PA);
        let r = lookup_combustion_gas(self.propellants, pc_safe, of)?;
        Ok(CombustionProductEvaluation {
            gas: r.state,
            clamped_pc: r.clamped_pc,
            clamped_of: r.clamped_of,
            of: Some(of),
        })
    }

    fn chamber_t0_dual(&self, p_pa: Dual, mdot_by_role: &IndexMap<String, Dual>) -> Dual {
        let mdot_ox = mdot_by_role
            .get("oxidizer")
            .copied()
            .unwrap_or_else(|| constant(0.0));
        let mdot_fuel = mdot_by_role
            .get("fuel")
            .copied()
            .unwrap_or_else(|| constant(0.0));
        // Same floors as the scalar path (dual max: derivative 0 while the
        // floor is active — the derivative of the clamped function).
        let of = max(
            div(abs(mdot_ox), max(abs(mdot_fuel), constant(MDOT_FLOOR_KG_S))),
            constant(OF_FLOOR),
        );
        let pc_safe = max(p_pa, constant(PC_FLOOR_PA));
        lookup_chamber_t0_dual(self.propellants, pc_safe, of)
    }
}

/// Build the thermochemistry model for a junction's `model` config, or
/// `None` for a model that closes the node without one (`fuelAir`, a mass and
/// enthalpy source on the ordinary rows).  The match is exhaustive so a new
/// model type fails to compile here rather than silently acting like CEA.
pub fn create_combustion_model(config: &JunctionModelConfig) -> Option<Box<dyn CombustionModel>> {
    match config {
        JunctionModelConfig::CeaTable { propellants, .. } => Some(Box::new(CeaTableModel {
            propellants: *propellants,
        })),
        JunctionModelConfig::FuelAir { .. } => None,
    }
}
