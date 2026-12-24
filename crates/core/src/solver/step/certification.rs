//! The certifying residual: the dimensionless norm on which a step may be
//! called converged.
//!
//! The raw norm ‖R‖₂ sums rows in different units (mass kg/s, momentum Pa,
//! energy W), so the momentum and energy rows dominate it by their own
//! magnitudes.  It is used only as an inner-loop STOPPING rule, where a value
//! that small means every row is small in every unit.  What certifies a step is
//! the row-floor-scaled norm computed here, with a floor per kind of row.

use crate::js_compat::js_max;
use crate::solver::dof_map::{DofKind, DofMap};
use crate::solver::kernel::NodeMassBalance;

use super::thresholds::{CERTIFY_FLOOR_MASS, CERTIFY_FLOOR_POWER, MASS_CONTENT_RESOLUTION};

/// The mass-row weight meaning "no flow scaling": the certifying bar itself
/// is judged against the plain floors.
pub(super) const UNWEIGHTED: f64 = 1.0;

/// Row-floor-scaled residual norm √Σ (Rᵢ / floorᵢ)², dimensionless.
///
/// Floors: mass rows (those opposite a pressure column), species mass rows
/// (opposite a mass fraction) and tank complementarity rows (opposite a tank
/// flow, in kg/s) `CERTIFY_FLOOR_MASS / mass_row_weight`
/// \[kg/s\], every other row (momentum \[Pa\], energy \[W\]) the
/// coarse `CERTIFY_FLOOR_POWER`.  Deliberately separate from the Newton row
/// scaling `Newton::row_scale` — that exists to condition the linear solve and leaves
/// the exact step invariant, whereas this judges whether a step may be called
/// converged.
///
/// The round-off-floor tests of the inner loop pass the flow-scaling weight of
/// the step (the mass rows are judged on the same flow-relative scale as the
/// merit norm); the certification bar passes [`UNWEIGHTED`].
pub(super) fn certifying_scaled_norm(dof: &DofMap, r: &[f64], mass_row_weight: f64) -> f64 {
    let mut acc = 0.0;
    for i in 0..dof.n_var {
        let kind = dof.kind_of(i);
        let floor = if matches!(
            kind,
            DofKind::P
                | DofKind::MassFraction
                | DofKind::ExchangeFlow
                | DofKind::SurfaceGasPressure
        ) {
            CERTIFY_FLOOR_MASS / mass_row_weight
        } else {
            CERTIFY_FLOOR_POWER
        };
        let v = r[i] / floor;
        acc += v * v;
    }
    acc.sqrt()
}

/// Largest mass imbalance of a node over a transient step, as a fraction of
/// the mass the step moves through it: |R_m| / max(Σ|ṁ|, `guard_flow`),
/// dimensionless.  0 when there is no node (or the solve is steady).
///
/// `guard_flow` \[kg/s\] is the flow the merit norm judges a mass row
/// against (`MASS_ROW_REF_FLOW` / mass-row weight), so a node that carries
/// less than the network's flow scale is held to the absolute imbalance the
/// inner stopping rule already accepts.  An imbalance within
/// MASS_CONTENT_RESOLUTION of the node's mass content ρ_prev·V per step is
/// no imbalance: there the storage term Δ(ρV)/dt is the difference of two
/// masses that agree to the precision of the density (a closed node at
/// rest, or a line drained to its boundary pressure, where ṁ·dt is below
/// one ulp of ρV).
pub(super) fn mass_balance_mismatch(balances: &[NodeMassBalance], guard_flow: f64) -> f64 {
    let mut worst = 0.0;
    for b in balances {
        if b.imbalance <= MASS_CONTENT_RESOLUTION * b.content_rate {
            continue;
        }
        worst = js_max(worst, b.imbalance / js_max(b.throughput, guard_flow));
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frozen step of issue #91 (0.1 L helium line at 2.0946 MPa,
    /// ρ = 3.352 kg/m³, dt = 0.1 s, 3e-9 m² orifice): the line keeps its
    /// mass while the orifice passes 5.150474e-6 kg/s.  Its certifying
    /// scaled residual, 8.04e-4, met the 1e-3 bar of tol = 1e-6; its mass
    /// imbalance is the whole throughput.
    #[test]
    fn a_node_that_keeps_the_mass_its_branch_carries_is_unbalanced() {
        let mdot = 5.150474e-6; // kg/s
        let frozen = [NodeMassBalance {
            imbalance: mdot,
            throughput: mdot,
            content_rate: 3.351973 * 1e-4 / 0.1,
        }];
        let m = mass_balance_mismatch(&frozen, mdot);
        assert_eq!(m, 1.0);
        assert!(!super::super::convergence::masses_settled(m, 1e-6));
    }

    /// An imbalance within MASS_CONTENT_RESOLUTION of the node's content per
    /// step is round-off of the storage term: a sealed two-phase tank at rest
    /// whose mass row sits at 6.5e-14 of ρV/dt (the K-Site LH₂ tank, HEOS)
    /// has no flow to compare it with and still balances.
    #[test]
    fn round_off_of_the_storage_term_is_no_imbalance() {
        let content_rate = 1.0; // kg/s
        let at_rest = [NodeMassBalance {
            imbalance: 6.5e-14 * content_rate,
            throughput: 0.0,
            content_rate,
        }];
        assert_eq!(mass_balance_mismatch(&at_rest, 1e-12), 0.0);
    }
}
