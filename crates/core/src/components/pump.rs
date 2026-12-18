use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::scalar::Scalar;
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
///
/// # Locked rotor
///
/// A stopped impeller is a fixed flow resistance: at N = 0 the four-quadrant
/// characteristic of a pump is a square law in the flow through the origin,
/// the same for forward and reverse flow in form (the complete
/// characteristics of Stepanoff, *Centrifugal and Axial Flow Pumps*, 2nd
/// ed., Wiley 1957, and Brennen, *Hydrodynamics of Pumps*, Oxford 1994).  With a locked-rotor
/// coefficient K_lr on reference area A the drop is
///
/// `ΔP_lr = K_lr ṁ|ṁ| / (2ρA²)`,
///
/// and below the blend speed ratio r_b = [`LOCKED_ROTOR_BLEND`] the pump
/// drop is `(1 − w) ΔP_lr − w ΔP_rise(Q, N)` with the cubic smoothstep
/// `w = 3s² − 2s³`, s = (N/N₀)/r_b.  Value and first derivatives are
/// continuous in ṁ and in N, at N = 0 the drop is ΔP_lr exactly, and at and
/// above r_b it is the affinity-scaled curve with the arithmetic of a pump
/// without the locked-rotor fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Pump {
    pub curve: Vec<Pair>,
    /// `(N₀, N)`: rated and operating speed \[rpm\], when the pump has a rated
    /// speed.
    pub speed: Option<PumpSpeed>,
    /// Operating speed written by a controller or a driving shaft \[rpm\];
    /// wins over `speed.operating` once set.
    pub speed_override: Option<f64>,
    /// Hydraulic over shaft power, for the shaft torque and the shaft power
    /// into the fluid; `None` is 1.
    pub efficiency: Option<f64>,
    /// Locked-rotor resistance at low speed.
    pub locked_rotor: Option<LockedRotor>,
}

/// Speed ratio N/N₀ below which a pump with a locked-rotor coefficient
/// blends from its affinity-scaled curve to the locked-rotor resistance.  A
/// numerical blending width, not a pump property: at r_b the scaled rise is
/// 1 % of the rated rise.
pub const LOCKED_ROTOR_BLEND: f64 = 0.1;

/// Locked-rotor loss coefficient and its reference area of a [`Pump`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LockedRotor {
    /// K_lr (dimensionless).
    pub k: f64,
    /// Reference flow area \[m²\].
    pub area: f64,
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
            locked_rotor: None,
        }
    }

    /// The locked-rotor coefficient K_lr on reference area `area` \[m²\];
    /// both are needed, otherwise the pump has none.
    pub fn with_locked_rotor(mut self, k: Option<f64>, area: Option<f64>) -> Self {
        self.locked_rotor = match (k, area) {
            (Some(k), Some(area)) => Some(LockedRotor { k, area }),
            _ => None,
        };
        self
    }

    /// Weight w of the affinity-scaled curve against the locked-rotor
    /// resistance at speed ratio `r`: the cubic smoothstep over
    /// [0, [`LOCKED_ROTOR_BLEND`]], 1 at and above it.
    pub fn blend_weight(r: f64) -> f64 {
        if !(r < LOCKED_ROTOR_BLEND) {
            return 1.0;
        }
        let s = (r / LOCKED_ROTOR_BLEND).max(0.0);
        s * s * (3.0 - 2.0 * s)
    }

    /// The speed ratio when the locked-rotor blend applies.
    fn locked_ratio(&self) -> Option<(LockedRotor, f64)> {
        let lr = self.locked_rotor?;
        let r = self.speed_ratio()?;
        (r < LOCKED_ROTOR_BLEND).then_some((lr, r))
    }

    /// Pump efficiency (hydraulic over shaft power) for the shaft torque and
    /// the shaft power into the fluid.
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
    /// \[m³/s\]: the absorbed power [`absorbed_power`](Self::absorbed_power)
    /// of the hydraulic power `q ΔP_rise(q)` over ω; 0 at rest (the rise
    /// vanishes with speed), without a rated speed and where the flow would
    /// drive the impeller.  Never negative.
    pub fn shaft_torque(&self, q: f64) -> f64 {
        let Some(n) = self.operating_speed() else {
            return 0.0;
        };
        let omega = n * std::f64::consts::PI / 30.0;
        if !(omega > 0.0) {
            return 0.0;
        }
        // The locked-rotor loss is dissipated in the casing and loads no
        // shaft; the hydraulic part fades out with its blend weight.
        let rise = match self.locked_ratio() {
            Some((_, r)) => Self::blend_weight(r) * self.rise(q),
            None => self.rise(q),
        };
        self.absorbed_power(q * rise) / omega
    }

    /// Shaft power \[W\] a pump absorbs at hydraulic power `h = Q ΔP_rise`
    /// \[W\], sign included: `h/η` while the pump works on the fluid
    /// (h ≥ 0), and 0 when h < 0.  The pump never delivers power to its
    /// shaft.
    ///
    /// h < 0 with the impeller turning forward is reverse flow against the
    /// rise, or forward flow beyond free delivery.  Both lie in the
    /// dissipation and braking regions of the four-quadrant (complete)
    /// characteristic, where a centrifugal pump absorbs shaft power rather
    /// than delivering it (Knapp, *Trans. ASME* 59, 1937; Stepanoff,
    /// *Centrifugal and Axial Flow Pumps*, 2nd ed., Wiley 1957; Brennen,
    /// *Hydrodynamics of Pumps*, Oxford 1994).  A single-quadrant curve
    /// carries no torque there, so the pump takes the energy-safe lower
    /// bound: no torque either way.  The braking torque of a real machine
    /// is not modeled; a four-quadrant characteristic in Suter's form
    /// (Suter, *Escher Wyss Mitteilungen*, 1966) would be the extension.
    ///
    /// The law is continuous at h = 0 (both branches are 0) with a kink in
    /// slope, 1/η against 0.  The kink is kept: the energy row's Jacobian at
    /// exactly h = 0 takes the h ≥ 0 branch, as the upwinding takes the
    /// forward branch at ṁ = 0.
    pub fn absorbed_power<S: Scalar>(&self, h: S) -> S {
        if h.value() >= 0.0 {
            h / self.efficiency.unwrap_or(1.0)
        } else {
            S::constant(0.0)
        }
    }

    /// Hydraulic power `Q ΔP_rise(Q)` \[W\] at mass flow `mdot` \[kg/s\]
    /// and density `rho` \[kg/m³\] of the node the flow leaves, Q = ṁ/ρ,
    /// sign included (negative for reverse flow against a positive rise).
    /// Inside the locked-rotor blend only the hydraulic part `w ΔP_rise`
    /// counts, as in [`shaft_torque`](Self::shaft_torque).
    pub fn hydraulic_power<S: Scalar>(&self, mdot: S, rho: S) -> S {
        let q = mdot / rho;
        let rise = match self.locked_ratio() {
            Some((_, r)) => self.rise_s(q) * Self::blend_weight(r),
            None => self.rise_s(q),
        };
        q * rise
    }

    /// Shaft power \[W\] at mass flow `mdot` and upstream density `rho`:
    /// the [`absorbed_power`](Self::absorbed_power) of the
    /// [`hydraulic_power`](Self::hydraulic_power), in either flow
    /// direction; ω times [`shaft_torque`](Self::shaft_torque) on a shaft,
    /// to rounding.
    pub fn shaft_power<S: Scalar>(&self, mdot: S, rho: S) -> S {
        self.absorbed_power(self.hydraulic_power(mdot, rho))
    }

    /// Power the pump adds to the energy balance of the fluid \[W\], in
    /// either flow direction, at the node the flow discharges into.  Where
    /// the fluid's enthalpy carries the flow work it is the absorbed shaft
    /// power P, so shaft and fluid work close exactly (and h does not change
    /// across the pump for h < 0).  Where it does not
    /// ([`FluidModel::enthalpy_includes_flow_work`](crate::fluids::FluidModel::enthalpy_includes_flow_work))
    /// it is the dissipation P − H: `H (1/η − 1)` for H ≥ 0 and `|H|` for
    /// H < 0, never negative and continuous at H = 0.
    pub fn power_into_fluid<S: Scalar>(&self, mdot: S, rho: S, flow_work: bool) -> S {
        let h = self.hydraulic_power(mdot, rho);
        let w = self.absorbed_power(h);
        if flow_work { w } else { w - h }
    }

    /// [`rise`](Self::rise) in a generic scalar.
    fn rise_s<S: Scalar>(&self, q: S) -> S {
        match self.speed_ratio() {
            None => self.interpolate_s(q),
            Some(r) if r > 0.0 => self.interpolate_s(q / r) * (r * r),
            Some(_) => S::constant(0.0),
        }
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

    /// Pressure drop from→to at mass flow `mdot` and density `rho` inside
    /// the locked-rotor blend (`locked_ratio` is `Some`).
    fn blended_drop<S: Scalar>(&self, lr: LockedRotor, r: f64, mdot: S, rho: S) -> S {
        let lock = mdot * mdot.abs() / rho * (lr.k / (2.0 * lr.area * lr.area));
        let w = Self::blend_weight(r);
        if !(r > 0.0) {
            return lock;
        }
        let rise = self.interpolate_s(mdot / rho / r) * (r * r);
        lock * (1.0 - w) - rise * w
    }

    /// [`interpolate`](Self::interpolate) in a generic scalar.
    fn interpolate_s<S: Scalar>(&self, q: S) -> S {
        let c = &self.curve;
        let n = c.len();
        if n == 0 {
            return S::constant(0.0);
        }
        if n == 1 {
            return S::constant(c[0][1]);
        }
        let x = q.value();
        let (a, b) = if x <= c[0][0] {
            (c[0], c[1])
        } else if x >= c[n - 1][0] {
            (c[n - 2], c[n - 1])
        } else {
            match c.windows(2).find(|w| x >= w[0][0] && x <= w[1][0]) {
                Some(w) => (w[0], w[1]),
                None => return S::constant(c[n - 1][1]),
            }
        };
        let dx = b[0] - a[0];
        if dx == 0.0 {
            return S::constant(a[1]);
        }
        (q - a[0]) * ((b[1] - a[1]) / dx) + a[1]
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
        if let Some((lr, r)) = self.locked_ratio() {
            return Ok(self.blended_drop(lr, r, mdot, rho));
        }
        let q = mdot / rho;
        Ok(-self.rise(q))
    }

    /// Exact derivatives with a locked-rotor coefficient; without one the
    /// row keeps its finite-difference Jacobian, as before.
    fn supports_dual(&self) -> bool {
        self.locked_rotor.is_some()
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        _mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        if let Some((lr, r)) = self.locked_ratio() {
            return Ok(self.blended_drop(lr, r, mdot, rho));
        }
        let r = self.speed_ratio();
        let q = mdot / rho;
        Ok(-match r {
            None => self.interpolate_s(q),
            Some(r) if r > 0.0 => self.interpolate_s(q / r) * (r * r),
            Some(_) => Dual::from(0.0),
        })
    }

    fn area(&self) -> Option<f64> {
        Some(1.0)
    }
}
