//! The certifying residual: the dimensionless norm on which a step may be
//! called converged.
//!
//! The raw norm ‖R‖₂ sums rows in different units (mass kg/s, momentum Pa,
//! energy W), so the momentum and energy rows dominate it by their own
//! magnitudes.  It is used only as an inner-loop STOPPING rule, where a value
//! that small means every row is small in every unit.  What certifies a step is
//! the row-floor-scaled norm computed here, with a floor per kind of row.

use crate::solver::dof_map::{DofKind, DofMap};

use super::thresholds::{CERTIFY_FLOOR_MASS, CERTIFY_FLOOR_POWER};

/// The mass-row weight meaning "no flow scaling": the certifying bar itself
/// is judged against the plain floors.
pub(super) const UNWEIGHTED: f64 = 1.0;

/// Row-floor-scaled residual norm √Σ (Rᵢ / floorᵢ)², dimensionless.
///
/// Floors: mass rows (those opposite a pressure column) `CERTIFY_FLOOR_MASS /
/// mass_row_weight` \[kg/s\], every other row (momentum \[Pa\], energy \[W\]) the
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
        let floor = if dof.kind_of(i) == DofKind::P {
            CERTIFY_FLOOR_MASS / mass_row_weight
        } else {
            CERTIFY_FLOOR_POWER
        };
        let v = r[i] / floor;
        acc += v * v;
    }
    acc.sqrt()
}
