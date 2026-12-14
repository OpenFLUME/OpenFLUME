//! Per-junction reporting summary (`solver/junctionSummary.ts`): the
//! thermochemistry model re-evaluated once at a given solved state.  Reporting
//! only — the coupling itself lives in the kernel's closure rows.  Shared by
//! the steady packer and the transient recorder.

use indexmap::IndexMap;

use super::types::{SolverContext, SolverError, SolverResult, StepState};
use crate::schema::JunctionSummary;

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
        let ev = jn
            .model
            .evaluate(pc, &mdot_by_role)
            .map_err(|e| SolverError::msg(e.to_string()))?;
        out.insert(
            jn.id.clone(),
            JunctionSummary {
                pc,
                product_temperature: state.node_t[jn.node_idx],
                mdot_by_role,
                mdot_total,
                of: ev.of,
                gas: ev.gas,
                clamped_pc: ev.clamped_pc,
                clamped_of: ev.clamped_of,
            },
        );
    }
    Ok(Some(out))
}
