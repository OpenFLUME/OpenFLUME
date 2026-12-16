//! Exact limit-cycle detection support.

use super::legacy_energy::TPicardDamp;
use crate::solver::conductor_h::HMap;
use crate::solver::outer_cycle::{OuterSnapshot, OuterSnapshotBuilder, OuterValue};
use crate::solver::types::{SolverContext, StepState};

#[allow(clippy::too_many_arguments)]
pub(super) fn snapshot_outer_carry(
    ctx: &SolverContext,
    state: &StepState,
    x: &[f64],
    trust_region_delta: f64,
    delta_tau: f64,
    roundoff_floor: f64,
    stalled_outers: usize,
    h_map: &HMap,
    damp: Option<&TPicardDamp>,
) -> OuterSnapshot {
    let ids: Vec<&str> = ctx.nodes.iter().map(|n| n.id.as_str()).collect();
    let num_map = |v: &[f64]| -> Vec<(&str, OuterValue<'_>)> {
        ids.iter()
            .zip(v)
            .map(|(k, x)| (*k, OuterValue::Num(*x)))
            .collect()
    };
    let mut b = OuterSnapshotBuilder::new();
    b.array(x)
        .num(trust_region_delta)
        .num(delta_tau)
        .num(roundoff_floor)
        .num(stalled_outers as f64)
        .array(&state.mdots);
    b.map("P", Some(&num_map(&state.node_p)));
    b.map("T", Some(&num_map(&state.node_t)));
    b.map("rho", Some(&num_map(&state.node_rho)));
    b.map("mu", Some(&num_map(&state.node_mu)));
    let h = state.node_h.as_ref().map(|v| num_map(v));
    b.map("h", h.as_deref());
    let q = state.node_quality.as_ref().map(|v| {
        ids.iter()
            .zip(v)
            .map(|(k, q)| (*k, q.map_or(OuterValue::Undefined, OuterValue::Num)))
            .collect::<Vec<_>>()
    });
    b.map("x", q.as_deref());
    let ph = state.node_phase.as_ref().map(|v| {
        ids.iter()
            .zip(v)
            .map(|(k, p)| {
                (
                    *k,
                    p.map_or(OuterValue::Undefined, |p| OuterValue::Str(p.as_str())),
                )
            })
            .collect::<Vec<_>>()
    });
    b.map("phase", ph.as_deref());
    // Species records (empty without species, like the TS empty map).
    let y_recs: Vec<(&str, Vec<(&str, f64)>)> = ids
        .iter()
        .zip(&state.node_y)
        .filter_map(|(k, y)| {
            y.as_ref()
                .map(|y| (*k, y.iter().map(|(s, v)| (s.as_str(), *v)).collect()))
        })
        .collect();
    let y_map: Vec<(&str, OuterValue<'_>)> = y_recs
        .iter()
        .map(|(k, rec)| (*k, OuterValue::Record(rec.as_slice())))
        .collect();
    b.map("Y", Some(&y_map));
    let solid: Vec<(&str, OuterValue<'_>)> = ctx
        .solid_nodes
        .iter()
        .zip(&state.solid_t)
        .map(|(s, t)| (s.id.as_str(), OuterValue::Num(*t)))
        .collect();
    b.map("solidT", Some(&solid));
    let hc: Vec<(&str, OuterValue<'_>)> = ctx
        .conductors
        .iter()
        .zip(h_map)
        .filter_map(|(c, h)| h.map(|h| (c.id.as_str(), OuterValue::Num(h))))
        .collect();
    b.map("hc", Some(&hc));
    if let Some(damp) = damp {
        for (&node, &(l, r)) in damp {
            let tag = format!("damp:{}", ctx.nodes[node].id);
            b.map(
                &tag,
                Some(&[("l", OuterValue::Num(l)), ("r", OuterValue::Num(r))]),
            );
        }
    }
    b.build()
}
