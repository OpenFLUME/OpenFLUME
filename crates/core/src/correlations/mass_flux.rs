//! `massFluxAtNode` / `conductorFluid` — tiny helpers shared by every model
//! path (port of `correlations/massFlux.ts`).

use super::types::{CorrelationBranch, CorrelationCtx};
use crate::fluids::FluidModel;

/// Documented mass-flux convention:
/// G = ṁ_node / flowArea, where ṁ_node = ½·Σ|mdot| over branches attached
/// to that node.  At mass conservation the half-sum equals the node's total
/// THROUGHFLOW: exact single-duct flow for series (2-branch) nodes, and the
/// full flow through the junction volume at tees/manifolds (3+ branches).
/// Note the manifold semantics deliberately: a correlation conductor at a
/// manifold node sees the whole throughflow over ITS OWN flowArea — not any
/// single attached pipe's mass flux, which is not well-defined at a node
/// shared by unequal branches.  Attach the conductor to a dedicated
/// series node when a specific pipe's G is intended.
///
/// A `mdots` shorter than `branches` reads the missing entries as NaN (the
/// TypeScript `Math.abs(undefined)`).
pub fn mass_flux_at_node(node_id: &str, branches: &[CorrelationBranch], mdots: &[f64]) -> f64 {
    let mut sum_abs_mdot = 0.0;
    for (j, b) in branches.iter().enumerate() {
        if b.from == node_id || b.to == node_id {
            sum_abs_mdot += mdots.get(j).copied().unwrap_or(f64::NAN).abs();
        }
    }
    sum_abs_mdot * 0.5
}

/// The fluid serving `fluid_node_id`: the per-node assignment when present,
/// else the context's default fluid.
pub fn conductor_fluid<'a>(ctx: &'a CorrelationCtx, fluid_node_id: &str) -> &'a dyn FluidModel {
    ctx.fluid_assignment
        .as_ref()
        .and_then(|a| a.node_fluid(fluid_node_id))
        .map(|f| f.as_ref())
        .unwrap_or(ctx.fluid.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branches() -> Vec<CorrelationBranch> {
        vec![
            CorrelationBranch::new("b0", "in", "n"),
            CorrelationBranch::new("b1", "n", "out"),
            CorrelationBranch::new("b2", "x", "y"),
        ]
    }

    #[test]
    fn half_the_sum_of_absolute_branch_flows_attached_to_the_node() {
        // series node: ½(|2| + |−2|) = 2 (the throughflow); the unattached
        // branch does not contribute
        assert_eq!(mass_flux_at_node("n", &branches(), &[2.0, -2.0, 9.0]), 2.0);
        assert_eq!(mass_flux_at_node("in", &branches(), &[2.0, -2.0, 9.0]), 1.0);
        assert_eq!(
            mass_flux_at_node("absent", &branches(), &[2.0, -2.0, 9.0]),
            0.0
        );
    }

    #[test]
    fn a_short_mdots_slice_reads_missing_entries_as_nan() {
        assert!(mass_flux_at_node("n", &branches(), &[2.0]).is_nan());
    }
}
