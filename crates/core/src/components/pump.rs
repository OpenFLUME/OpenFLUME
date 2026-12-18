use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::schema::Pair;

/// Pump: pressure rise vs volumetric flow.  Negative pressure drop (i.e., a
/// rise) in the from→to direction.
///
/// With a rated speed N₀ the curve is the rated-speed characteristic and the
/// operating speed N scales it by the affinity laws for a fixed impeller
/// (flow ∝ N, head ∝ N², so pressure rise ∝ N² at constant density; Karassik
/// et al., *Pump Handbook*, 4th ed., McGraw-Hill 2008):
///
/// `ΔP_rise(Q, N) = (N/N₀)² · ΔP₀(Q · N₀/N)`.
///
/// At N = 0 the rise is 0, the limit of the scaled curve.  A pump without a
/// rated speed evaluates the curve directly, with no scaling arithmetic.
#[derive(Debug, Clone, PartialEq)]
pub struct Pump {
    pub curve: Vec<Pair>,
    /// `(N₀, N)`: rated and operating speed \[rpm\], when the pump has a rated
    /// speed.
    pub speed: Option<PumpSpeed>,
    /// Operating speed written by a controller or a driving shaft \[rpm\];
    /// wins over `speed.operating` once set.
    pub speed_override: Option<f64>,
    /// Hydraulic over shaft power, for the shaft torque; `None` is 1.
    pub efficiency: Option<f64>,
}

/// Rated and operating shaft speed of a [`Pump`] \[rpm\].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PumpSpeed {
    pub rated: f64,
    pub operating: f64,
}

impl Pump {
    pub fn new(curve: Vec<Pair>) -> Self {
        Self {
            curve,
            speed: None,
            speed_override: None,
            efficiency: None,
        }
    }

    /// Pump efficiency (hydraulic over shaft power) for the shaft torque.
    pub fn with_efficiency(mut self, efficiency: Option<f64>) -> Self {
        self.efficiency = efficiency;
        self
    }

    /// Operating speed \[rpm\], or `None` for a pump without a rated speed.
    pub fn operating_speed(&self) -> Option<f64> {
        let s = self.speed?;
        Some(self.speed_override.unwrap_or(s.operating))
    }

    /// Torque the pump draws from its shaft \[N·m\] at volumetric flow `q`
    /// \[m³/s\]: shaft power `q ΔP_rise(q)/η` over ω; 0 at rest (the rise
    /// vanishes with speed) and without a rated speed.
    pub fn shaft_torque(&self, q: f64) -> f64 {
        let Some(n) = self.operating_speed() else {
            return 0.0;
        };
        let omega = n * std::f64::consts::PI / 30.0;
        if !(omega > 0.0) {
            return 0.0;
        }
        q * self.rise(q) / self.efficiency.unwrap_or(1.0) / omega
    }

    /// The curve at rated speed `rated`, run at `operating` \[rpm\].
    pub fn with_speed(mut self, rated: f64, operating: f64) -> Self {
        self.speed = Some(PumpSpeed { rated, operating });
        self
    }

    /// Set the operating speed \[rpm\] from outside the component (a
    /// controller output or a shaft that drives the pump).  Takes effect on
    /// the next solve.  Needs a rated speed; without one the pump ignores it.
    pub fn set_speed(&mut self, n: f64) {
        self.speed_override = Some(n);
    }

    /// Current speed ratio N/N₀, or `None` for a pump without a rated speed.
    pub fn speed_ratio(&self) -> Option<f64> {
        let s = self.speed?;
        Some(self.speed_override.unwrap_or(s.operating) / s.rated)
    }

    /// Pressure rise \[Pa\] at volumetric flow `q` \[m³/s\] and the current
    /// speed (affinity-scaled curve).
    pub fn rise(&self, q: f64) -> f64 {
        match self.speed_ratio() {
            None => self.interpolate(q),
            Some(r) if r > 0.0 => r * r * self.interpolate(q / r),
            Some(_) => 0.0,
        }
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
        Ok(-self.rise(q))
    }

    fn area(&self) -> Option<f64> {
        Some(1.0)
    }
}
