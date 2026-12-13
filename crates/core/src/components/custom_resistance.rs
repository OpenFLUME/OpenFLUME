use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::scalar::Scalar;
use crate::schema::{Pair, ResistanceK};

/// Custom K-factor resistance: constant K or a Reynolds-dependent K(Re) table.
///
/// `ΔP = K · ṁ·|ṁ| / (2 ρ A²)`, K from `k`:
///   * number       — constant (identical to `FlowResistance`);
///   * `{ kTable }` — piecewise-linear K(Re) on `[Re, K]` breakpoints with Re
///     strictly increasing; K is CLAMPED to the endpoint values outside the
///     tabulated Re range.
///
/// `Re = ρ·|v|·D/μ` with `v = ṁ/(ρ·A)`; `diameter` is required when a table is
/// used.  With `μ ≤ 0` Re is taken as `+∞` (fully-turbulent endpoint K).
///
/// The TypeScript scalar path takes `μ ≤ 0 → ∞` while its dual path only
/// maps a non-finite Re; they differ only for `μ < 0`, which is non-physical
/// (validation rejects it), so the single generic path uses the scalar rule.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomResistance {
    pub k: ResistanceK,
    pub area: f64,
    pub diameter: Option<f64>,
}

impl CustomResistance {
    pub fn new(k: ResistanceK, area: f64, diameter: Option<f64>) -> Self {
        Self { k, area, diameter }
    }

    fn table(&self) -> &[Pair] {
        match &self.k {
            ResistanceK::Table { k_table } => k_table,
            // Only meaningful for a { kTable } spec; an empty table is
            // handled by every caller.
            ResistanceK::Constant(_) => &[],
        }
    }

    /// Tabulated K at a scalar Re, clamped to the endpoints.  Only meaningful
    /// when `k` is a `{ kTable }` spec.
    pub fn k_at_re(&self, re: f64) -> f64 {
        let table = self.table();
        let (Some(first), Some(last)) = (table.first(), table.last()) else {
            return f64::NAN;
        };
        if re <= first[0] {
            return first[1];
        }
        if re >= last[0] {
            return last[1];
        }
        for w in table.windows(2) {
            let (a, b) = (w[0], w[1]);
            if re >= a[0] && re <= b[0] {
                let dx = b[0] - a[0];
                if dx == 0.0 {
                    return a[1];
                }
                let frac = (re - a[0]) / dx;
                return a[1] + frac * (b[1] - a[1]);
            }
        }
        last[1]
    }

    /// Local piecewise-linear slope dK/dRe at Re (0 outside the range).
    fn k_slope_at_re(&self, re: f64) -> f64 {
        let table = self.table();
        let (Some(first), Some(last)) = (table.first(), table.last()) else {
            return 0.0;
        };
        if re <= first[0] || re >= last[0] {
            return 0.0;
        }
        for w in table.windows(2) {
            let (a, b) = (w[0], w[1]);
            if re >= a[0] && re <= b[0] {
                let dx = b[0] - a[0];
                if dx == 0.0 {
                    return 0.0;
                }
                return (b[1] - a[1]) / dx;
            }
        }
        0.0
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, mu: S) -> S {
        let k = match &self.k {
            ResistanceK::Constant(k) => S::constant(*k),
            ResistanceK::Table { .. } => {
                let d = self.diameter.unwrap_or(f64::NAN);
                let v = mdot / (rho * self.area);
                if mu.value() <= 0.0 {
                    // mu = 0 limit: fully-turbulent endpoint K, constant in Re.
                    S::constant(self.k_at_re(f64::INFINITY))
                } else {
                    let re = (rho * v.abs() * d) / mu;
                    if !re.value().is_finite() {
                        S::constant(self.k_at_re(f64::INFINITY))
                    } else {
                        // Piecewise-linear K(Re): exact dual via the local
                        // slope segment (zero correction for plain f64).
                        let kv = self.k_at_re(re.value());
                        let slope = self.k_slope_at_re(re.value());
                        S::constant(kv) + (re - S::constant(re.value())) * slope
                    }
                }
            }
        };
        (k * mdot * mdot.abs()) / (rho * 2.0 * self.area * self.area)
    }
}

impl BranchComponent for CustomResistance {
    fn type_name(&self) -> &'static str {
        "customResistance"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(self.drop_generic(mdot, rho, mu))
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Ok(self.drop_generic(mdot, rho, mu))
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }
}
