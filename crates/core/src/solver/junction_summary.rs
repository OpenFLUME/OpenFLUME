//! Per-junction reporting summary: the thermochemistry model re-evaluated once
//! at a given solved state (for a `fuelAir` burner, the products' properties).  Reporting only — the coupling itself lives in the
//! kernel's closure rows.  Shared by the steady packer and the transient
//! recorder.

use indexmap::IndexMap;

use super::types::{JunctionClosure, SolverContext, SolverResult, StepState};
use crate::fluids::ThermallyPerfectGas;
use crate::schema::{CombustionGasState, JunctionSummary};

pub fn compute_junction_summaries(
    ctx: &SolverContext,
    state: &StepState,
) -> SolverResult<Option<IndexMap<String, JunctionSummary>>> {
    if ctx.junctions.is_empty() {
        return Ok(None);
    }
    let mut out = IndexMap::new();
    for jn in &ctx.junctions {
        let mut mdot_by_role = IndexMap::new();
        let mut mdot_total = 0.0;
        for (role, idxs) in &jn.role_branches {
            let mut sum = 0.0;
            for &j in idxs {
                sum += state.mdots[j].abs();
            }
            mdot_by_role.insert(role.clone(), sum);
            mdot_total += sum;
        }
        let pc = state.node_p[jn.node_idx];
        let product_temperature = state.node_t[jn.node_idx];
        let summary = match &jn.closure {
            JunctionClosure::Thermochemistry { model, .. } => {
                let ev = model.evaluate(pc, &mdot_by_role)?;
                JunctionSummary {
                    pc,
                    product_temperature,
                    mdot_by_role,
                    mdot_total,
                    of: ev.of,
                    fuel_air_ratio: None,
                    gas: ev.gas,
                    clamped_pc: ev.clamped_pc,
                    clamped_of: ev.clamped_of,
                }
            }
            JunctionClosure::FuelAir(fuel) => {
                mdot_by_role.insert("fuel".to_string(), fuel.fuel_flow);
                let products = ctx.node_fluid[jn.node_idx]
                    .as_any()
                    .downcast_ref::<ThermallyPerfectGas>();
                let (far, gas) = match products {
                    Some(g) => (g.fuel_air_ratio(), burner_gas(g, product_temperature)),
                    None => (f64::NAN, nan_gas()),
                };
                // The products are held at stoichiometric when the flows ask
                // for a rich mixture: report it as a clamped mixture ratio.
                let rich = products.is_some_and(|g| {
                    ctx.burner_fuel_air_ratio(jn, fuel, |j| state.mdots[j])
                        .is_some_and(|f| f > g.fuel().stoichiometric_far())
                });
                JunctionSummary {
                    pc,
                    product_temperature,
                    mdot_by_role,
                    mdot_total: mdot_total + fuel.fuel_flow,
                    of: None,
                    fuel_air_ratio: Some(far),
                    gas,
                    clamped_pc: false,
                    clamped_of: rich,
                }
            }
        };
        out.insert(jn.id.clone(), summary);
    }
    Ok(Some(out))
}

/// The thermally perfect products of a burner at temperature `t`.
fn burner_gas(g: &ThermallyPerfectGas, t: f64) -> CombustionGasState {
    let r = g.gas_constant();
    let gamma: f64 = g.gamma(t);
    let cstar = (r * t / gamma).sqrt()
        * crate::js_compat::js_pow((gamma + 1.0) / 2.0, (gamma + 1.0) / (2.0 * (gamma - 1.0)));
    CombustionGasState {
        t0: t,
        mw: g.molar_mass(),
        r,
        gamma,
        cp: g.cp(t),
        mu: g.viscosity(t),
        cstar,
    }
}

fn nan_gas() -> CombustionGasState {
    CombustionGasState {
        t0: f64::NAN,
        mw: f64::NAN,
        r: f64::NAN,
        gamma: f64::NAN,
        cp: f64::NAN,
        mu: f64::NAN,
        cstar: f64::NAN,
    }
}
