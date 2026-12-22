//! Heat-exchanger duties at a solved state, for the energy closure and the
//! steady result.  The Newton residual evaluates the same closure through
//! `kernel::NewtonKernel` on its iterate; this module reads the published
//! state the same way (upstream node by the sign of ṁ, its `(P, h)` and the
//! upstream node's fluid, a mixture at its composition in the state), so the
//! closure and the residual agree.

use indexmap::IndexMap;

use super::kernel::state_cp;
use super::props::safe_state_ph;
use super::types::{SolverContext, SolverError, SolverResult, StepState};
use crate::components::heat_exchanger::{DutyEval, StreamInlet};
use crate::fluids::FluidModelExt;
use crate::schema::{BranchId, HeatExchangerResult};

/// One exchanger at a state.
#[derive(Debug, Clone, Copy)]
pub struct ExchangerAtState {
    pub this: StreamInlet<f64>,
    pub other: StreamInlet<f64>,
    pub up_this: usize,
    pub up_other: usize,
    /// Outlet (downstream) node of each stream.
    pub dn_this: usize,
    pub dn_other: usize,
    pub eval: DutyEval<f64>,
}

fn inlet(
    ctx: &SolverContext,
    state: &StepState,
    j: usize,
) -> SolverResult<(StreamInlet<f64>, usize, usize, bool)> {
    let b = &ctx.branches[j];
    let mdot = state.mdots[j];
    let reversed = mdot < 0.0;
    let (up, dn) = if reversed {
        (b.to_idx, b.from_idx)
    } else {
        (b.from_idx, b.to_idx)
    };
    let fluid = &ctx.fluid_of(state, up)?;
    let p = state.node_p[up];
    let h = match state.h(up) {
        Some(h) => h,
        None => fluid.enthalpy_pt(p, state.node_t[up])?,
    };
    let st = safe_state_ph(&**fluid, p, h)?;
    Ok((
        StreamInlet {
            p,
            h,
            t: st.t,
            cp: state_cp(&**fluid, p, &st)?,
            mdot: mdot.abs(),
        },
        up,
        dn,
        reversed,
    ))
}

/// Every exchanger of the network at `state`, in branch order.
pub fn exchangers_at_state(
    ctx: &SolverContext,
    state: &StepState,
) -> SolverResult<Vec<ExchangerAtState>> {
    let mut out = Vec::with_capacity(ctx.heat_exchangers.len());
    for (k, hx) in ctx.heat_exchangers.iter().enumerate() {
        let (this, up_this, dn_this, rev_this) = inlet(ctx, state, hx.branch)?;
        let (other, up_other, dn_other, rev_other) = inlet(ctx, state, hx.other)?;
        let eval = ctx.heat_exchanger(k).duty(
            rev_this != rev_other,
            &this,
            &other,
            &*ctx.fluid_of(state, up_this)?,
            &*ctx.fluid_of(state, up_other)?,
        )?;
        out.push(ExchangerAtState {
            this,
            other,
            up_this,
            up_other,
            dn_this,
            dn_other,
            eval,
        });
    }
    Ok(out)
}

/// Exchanger heat that leaves with a stream into a boundary node \[W\]:
/// heat no internal energy row holds (positive: heat added to a stream).
pub fn exchanger_heat_into_boundaries(ctx: &SolverContext, exchangers: &[ExchangerAtState]) -> f64 {
    let mut q = 0.0;
    for x in exchangers {
        if ctx.nodes[x.dn_this].internal.is_none() {
            q += x.eval.q;
        }
        if ctx.nodes[x.dn_other].internal.is_none() {
            q -= x.eval.q;
        }
    }
    q
}

/// Fail when an exchanger with a nonzero duty delivers it into a boundary
/// node: a stream whose flow reversed out through its drawn inlet, which
/// validation cannot see.  The kernel adds a duty only to the energy row of
/// an internal outlet node, so the duty would leave the balance unrecorded.
pub fn check_exchanger_outlets(ctx: &SolverContext, state: &StepState) -> SolverResult<()> {
    if ctx.heat_exchangers.is_empty() {
        return Ok(());
    }
    let exchangers = exchangers_at_state(ctx, state)?;
    for (k, x) in exchangers.iter().enumerate() {
        if x.eval.q == 0.0 {
            continue;
        }
        let hx = &ctx.heat_exchangers[k];
        for (j, dn, q) in [
            (hx.branch, x.dn_this, x.eval.q),
            (hx.other, x.dn_other, -x.eval.q),
        ] {
            if ctx.nodes[dn].internal.is_none() {
                return Err(SolverError::HxDutyIntoBoundary {
                    exchanger: ctx.branches[hx.branch].id.clone(),
                    stream: ctx.branches[j].id.clone(),
                    node: ctx.nodes[dn].id.clone(),
                    duty: q,
                });
            }
        }
    }
    Ok(())
}

/// Exchanger heat delivered into `node` \[W\].
pub fn exchanger_heat_into(exchangers: &[ExchangerAtState], node: usize) -> f64 {
    let mut q = 0.0;
    for x in exchangers {
        if x.dn_this == node {
            q += x.eval.q;
        }
        if x.dn_other == node {
            q -= x.eval.q;
        }
    }
    q
}

/// Outlet temperature of a stream that receives `q` \[W\]: `T(P_in, h_in + q/ṁ)`.
fn outlet_temperature(
    ctx: &SolverContext,
    up: usize,
    s: &StreamInlet<f64>,
    q: f64,
) -> SolverResult<f64> {
    if !(s.mdot > 0.0) {
        return Ok(s.t);
    }
    Ok(safe_state_ph(&*ctx.node_fluid[up], s.p, s.h + q / s.mdot)?.t)
}

/// The steady result entries of every exchanger, and a warning for each one
/// whose outlet temperatures cross.
pub fn heat_exchanger_results(
    ctx: &SolverContext,
    state: &StepState,
) -> SolverResult<(IndexMap<BranchId, HeatExchangerResult>, Vec<String>)> {
    let mut results = IndexMap::new();
    let mut warnings = Vec::new();
    check_exchanger_outlets(ctx, state)?;
    let exchangers = exchangers_at_state(ctx, state)?;
    for (k, x) in exchangers.iter().enumerate() {
        let id = &ctx.branches[ctx.heat_exchangers[k].branch].id;
        let q = x.eval.q;
        let this_out = outlet_temperature(ctx, x.up_this, &x.this, q)?;
        let other_out = outlet_temperature(ctx, x.up_other, &x.other, -q)?;
        let (hot_out, cold_out) = if x.this.t >= x.other.t {
            (this_out, other_out)
        } else {
            (other_out, this_out)
        };
        let cross = q != 0.0 && cold_out > hot_out;
        if cross {
            warnings.push(format!(
                "heat exchanger {id}: temperature cross, the cold stream leaves at {cold_out:.2} K, above the hot outlet at {hot_out:.2} K; a single counterflow pass delivers this, a multipass or shell-and-tube exchanger with this UA does not"
            ));
        }
        results.insert(
            id.clone(),
            HeatExchangerResult {
                duty: q.abs(),
                this_heat_rate: q,
                effectiveness: x.eval.effectiveness,
                ntu: x.eval.ntu,
                capacity_ratio: x.eval.capacity_ratio,
                this_inlet_temperature: x.this.t,
                this_outlet_temperature: this_out,
                other_inlet_temperature: x.other.t,
                other_outlet_temperature: other_out,
                approach_temperature: x.eval.pinch,
                temperature_cross: cross,
            },
        );
    }
    Ok((results, warnings))
}
