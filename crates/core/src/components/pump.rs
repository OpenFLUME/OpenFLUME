use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::schema::Pair;

/// Pump: pressure rise vs volumetric flow.  Negative pressure drop (i.e., a
/// rise) in the from→to direction.
#[derive(Debug, Clone, PartialEq)]
pub struct Pump {
    pub curve: Vec<Pair>,
}

impl Pump {
    pub fn new(curve: Vec<Pair>) -> Self {
        Self { curve }
    }

    /// Pressure rise at volumetric flow `q`: piecewise linear, extrapolated
    /// along the end segments.
    pub fn interpolate(&self, q: f64) -> f64 {
        let c = &self.curve;
        let n = c.len();
        if n == 0 {
            return 0.0;
        }
        if n == 1 {
            return c[0][1];
        }
        if q <= c[0][0] {
            let slope = (c[1][1] - c[0][1]) / (c[1][0] - c[0][0]);
            return c[0][1] + slope * (q - c[0][0]);
        }
        if q >= c[n - 1][0] {
            let slope = (c[n - 1][1] - c[n - 2][1]) / (c[n - 1][0] - c[n - 2][0]);
            return c[n - 1][1] + slope * (q - c[n - 1][0]);
        }
        for w in c.windows(2) {
            let (a, b) = (w[0], w[1]);
            if q >= a[0] && q <= b[0] {
                let dx = b[0] - a[0];
                if dx == 0.0 {
                    return a[1];
                }
                let frac = (q - a[0]) / dx;
                return a[1] + frac * (b[1] - a[1]);
            }
        }
        c[n - 1][1]
    }
}

impl BranchComponent for Pump {
    fn type_name(&self) -> &'static str {
        "pump"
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
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        let q = mdot / rho;
        Ok(-self.interpolate(q))
    }

    fn area(&self) -> Option<f64> {
        Some(1.0)
    }
}
