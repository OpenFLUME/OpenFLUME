use crate::math::DetMath;
use std::any::Any;

use super::pipe::STANDARD_GRAVITY;
use super::rect_channel::{
    RectSection, rect_friction_drop, rect_laminar_resistance, rect_laminar_resistance_generic,
    rect_section,
};
use super::{BranchComponent, ComponentResult, ComponentSnapshot, DropContext};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, SwameeJainClosureParams};
use crate::dual::Dual;
use crate::js_compat::js_min;
use crate::scalar::Scalar;
use crate::schema::{CapillaryChannelStatus, ChannelEnd, StopValve};

/// Standard-gravity magnitude [m/s²] — the schema default along −z.
pub const CAPILLARY_GRAVITY: f64 = STANDARD_GRAVITY;

/// Default liquid–air surface tension [N/m] (water, ~22 °C).
pub const DEFAULT_SURFACE_TENSION: f64 = 0.072;
/// Default gas (air) dynamic viscosity [Pa·s] at ~20 °C.
pub const DEFAULT_GAS_VISCOSITY: f64 = 1.81e-5;
/// Default sidewall expansion angle \[deg\] of a stop (burst) valve: an abrupt
/// widening.
pub const DEFAULT_STOP_VALVE_EXPANSION: f64 = 90.0;
/// A pinned or trapped channel is modelled as closed: its resistance is this
/// multiple of the channel's own full-liquid laminar resistance.  The
/// resulting leak is ~1e-6 of the open-channel flow at the same ΔP, and it
/// never moves a meniscus (pinned fronts are not advanced).
pub const CLOSED_RESISTANCE_FACTOR: f64 = 1e6;

/// Which end liquid entered from: `+1` = `from`, `−1` = `to`, `0` = none yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillSide {
    None,
    From,
    To,
}

impl FillSide {
    /// The signed value used in the momentum balance.
    pub fn sign(self) -> f64 {
        match self {
            FillSide::None => 0.0,
            FillSide::From => 1.0,
            FillSide::To => -1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CapillaryChannelOptions {
    pub width: f64,
    pub height: f64,
    pub length: f64,
    pub elevation_change: Option<f64>,
    /// Advancing contact angle \[deg\] on every wall unless overridden below.
    pub contact_angle: f64,
    pub contact_angle_top: Option<f64>,
    pub contact_angle_bottom: Option<f64>,
    /// Both sidewalls (the walls `width` apart).
    pub contact_angle_sides: Option<f64>,
    pub surface_tension: Option<f64>,
    /// Override of the geometric capillary pressure \[Pa\] (e.g. a pillar-array
    /// capillary pump, paper or another non-rectangular wick).
    pub capillary_pressure: Option<f64>,
    pub gas_viscosity: Option<f64>,
    pub initial_fill: Option<f64>,
    pub initial_fill_from: Option<ChannelEnd>,
    pub stop_valve: Option<StopValve>,
    pub friction_params: Option<SwameeJainClosureParams>,
}

fn deg(a: f64) -> f64 {
    (a * std::f64::consts::PI) / 180.0
}

/// Young–Laplace capillary pressure \[Pa\] of a meniscus in a rectangular
/// channel (positive = the meniscus pulls liquid INTO the dry part):
///
/// `P_cap = γ [ (cos θ_top + cos θ_bottom) / h + 2 cos θ_sides / w ]`.
pub fn rect_capillary_pressure(
    width: f64,
    height: f64,
    surface_tension: f64,
    theta_top: f64,
    theta_bottom: f64,
    theta_sides: f64,
) -> f64 {
    surface_tension
        * ((deg(theta_top).dcos() + deg(theta_bottom).dcos()) / height
            + (2.0 * deg(theta_sides).dcos()) / width)
}

/// Burst pressure \[Pa\] of a capillary stop valve: the channel's sidewalls open
/// out at `expansion_angle` β (90° = abrupt) into a wider chamber while the
/// top and bottom walls continue, the planar-chip geometry of Cho, Kim, Kang &
/// Kim, J. Colloid Interface Sci. 306 (2007) 379:
///
/// `ΔP_burst = −γ [ (cos θ_top + cos θ_bottom)/h + 2 cos(θ_x) / w ]`,
/// `θ_x = min(θ_sides + β, 180°)`.
///
/// A value ≤ 0 means the expansion does not stop the front.
pub fn rect_burst_pressure(
    width: f64,
    height: f64,
    surface_tension: f64,
    theta_top: f64,
    theta_bottom: f64,
    theta_sides: f64,
    expansion_angle: f64,
) -> f64 {
    let theta_star = js_min(theta_sides + expansion_angle, 180.0);
    -rect_capillary_pressure(
        width,
        height,
        surface_tension,
        theta_top,
        theta_bottom,
        theta_star,
    )
}

/// Stop valve, resolved: the node end it sits at and its burst pressure
/// (> 0; a non-positive geometric value disables the valve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedStopValve {
    pub end: ChannelEnd,
    pub burst_pressure: f64,
}

/// Value copy of the fill state ([`BranchComponent::snapshot_state`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapillarySnapshot {
    pub fill: f64,
    pub side: FillSide,
    pub status: CapillaryChannelStatus,
}

/// Rectangular microchannel that can be partly filled with liquid, the rest
/// being gas — the building block of capillary-driven ("capillaric") circuits:
/// capillary filling, capillary pumps, stop/burst valves, trigger valves and
/// air-trap detection.
///
/// The network fluid (incompressible) is the liquid.  Gas is treated as
/// incompressible and vented through dry nodes, so a single volumetric flow
/// `Q = ṁ/ρ_liquid` runs through every branch, liquid and gas alike: wherever
/// liquid advances, the same volume of gas is pushed ahead of it.  With a
/// meniscus at distance `s` from the wet end, the branch momentum balance is
/// (from → to)
///
/// ```text
///   P_from − P_to = R_liq(s) Q + R_gas(L − s) Q − side · P_cap + ρ g Δz s/L,
/// ```
///
/// where `side` = +1 when liquid entered from `from`, −1 from `to`.  R are
/// exact rectangular-duct resistances (liquid with the network viscosity,
/// including the turbulent blend; gas laminar with `gas_viscosity`).
///
/// The fill state (`s`, `side`, `status`) is NOT changed during a Newton
/// solve: the channel's pressure drop is a pure, linear-in-ṁ function of
/// frozen state.  `capillary::CapillaryNetwork` owns the time integration and
/// every topological event — fronts starting at newly wetted nodes,
/// stop-valve pinning and bursting, trigger-valve release and gas trapping —
/// once per accepted transient step.  Steady solves use the initial state (a
/// quasi-steady snapshot).
#[derive(Debug, Clone, PartialEq)]
pub struct CapillaryChannel {
    pub width: f64,
    pub height: f64,
    pub length: f64,
    pub elevation_change: f64,
    pub area: f64,
    pub hydraulic_diameter: f64,
    pub surface_tension: f64,
    pub gas_viscosity: f64,
    /// Capillary pressure \[Pa\] of a moving meniscus (positive = wicking).
    pub capillary_pressure: f64,
    pub stop_valve: Option<ResolvedStopValve>,
    pub initial_fill: f64,
    pub initial_fill_from: ChannelEnd,
    section: RectSection,
    friction_params: SwameeJainClosureParams,
    /// Gas resistance per unit length [Pa·s/m⁴].
    gas_resistance_per_length: f64,

    /// Liquid length \[m\], measured from the end liquid entered by.
    pub fill: f64,
    pub side: FillSide,
    pub status: CapillaryChannelStatus,
}

impl CapillaryChannel {
    /// Laminar flow guess (see `RectChannel::DEFAULT_INITIAL_MDOT`).
    pub const DEFAULT_INITIAL_MDOT: f64 = 1e-9;

    pub fn new(o: &CapillaryChannelOptions) -> Self {
        let section = rect_section(o.width, o.height);
        let surface_tension = o.surface_tension.unwrap_or(DEFAULT_SURFACE_TENSION);
        let gas_viscosity = o.gas_viscosity.unwrap_or(DEFAULT_GAS_VISCOSITY);
        let t_top = o.contact_angle_top.unwrap_or(o.contact_angle);
        let t_bottom = o.contact_angle_bottom.unwrap_or(o.contact_angle);
        let t_sides = o.contact_angle_sides.unwrap_or(o.contact_angle);
        let capillary_pressure = o.capillary_pressure.unwrap_or_else(|| {
            rect_capillary_pressure(o.width, o.height, surface_tension, t_top, t_bottom, t_sides)
        });
        let stop_valve = o.stop_valve.as_ref().and_then(|sv| {
            let burst = sv.burst_pressure.unwrap_or_else(|| {
                rect_burst_pressure(
                    o.width,
                    o.height,
                    surface_tension,
                    t_top,
                    t_bottom,
                    t_sides,
                    sv.expansion_angle.unwrap_or(DEFAULT_STOP_VALVE_EXPANSION),
                )
            });
            (burst > 0.0).then_some(ResolvedStopValve {
                end: sv.end.unwrap_or(ChannelEnd::To),
                burst_pressure: burst,
            })
        });
        Self {
            width: o.width,
            height: o.height,
            length: o.length,
            elevation_change: o.elevation_change.unwrap_or(0.0),
            area: section.area,
            hydraulic_diameter: section.hydraulic_diameter,
            surface_tension,
            gas_viscosity,
            capillary_pressure,
            stop_valve,
            initial_fill: o.initial_fill.unwrap_or(0.0),
            initial_fill_from: o.initial_fill_from.unwrap_or(ChannelEnd::From),
            section,
            friction_params: o
                .friction_params
                .unwrap_or(DEFAULT_CLOSURE_PARAMS.swamee_jain),
            gas_resistance_per_length: rect_laminar_resistance(
                o.width,
                o.height,
                1.0,
                gas_viscosity,
            ),
            fill: 0.0,
            side: FillSide::None,
            status: CapillaryChannelStatus::Dry,
        }
    }

    /// Liquid volume fraction in [0, 1].
    pub fn fill_fraction(&self) -> f64 {
        if self.length > 0.0 {
            self.fill / self.length
        } else {
            0.0
        }
    }

    /// True while the channel is blocked (pinned meniscus or trapped gas).
    pub fn closed(&self) -> bool {
        matches!(
            self.status,
            CapillaryChannelStatus::PinnedInlet
                | CapillaryChannelStatus::PinnedOutlet
                | CapillaryChannelStatus::Trapped
        )
    }

    /// Burst pressure at node end `end`, or `None` when no valve is there.
    pub fn burst_pressure_at(&self, end: ChannelEnd) -> Option<f64> {
        self.stop_valve
            .filter(|sv| sv.end == end)
            .map(|sv| sv.burst_pressure)
    }

    /// Full-liquid laminar resistance [Pa·s/m³] at liquid viscosity μ.
    pub fn liquid_resistance(&self, mu: f64) -> f64 {
        rect_laminar_resistance(self.width, self.height, self.length, mu)
    }

    /// Full-gas laminar resistance [Pa·s/m³].
    pub fn gas_resistance(&self) -> f64 {
        self.gas_resistance_per_length * self.length
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, mu: S) -> S {
        let q = mdot / rho;
        let g = rho * CAPILLARY_GRAVITY * self.elevation_change;
        match self.status {
            CapillaryChannelStatus::PinnedInlet
            | CapillaryChannelStatus::PinnedOutlet
            | CapillaryChannelStatus::Trapped => {
                // Linear in μ: the dual path scales the unit-viscosity value.
                let closed =
                    rect_laminar_resistance_generic(self.width, self.height, self.length, mu)
                        * CLOSED_RESISTANCE_FACTOR;
                closed * q
            }
            CapillaryChannelStatus::Dry => q * (self.gas_resistance_per_length * self.length),
            CapillaryChannelStatus::Full => {
                rect_friction_drop(
                    &self.section,
                    self.length,
                    0.0,
                    &self.friction_params,
                    mdot,
                    rho,
                    mu,
                ) + g
            }
            CapillaryChannelStatus::Filling => {
                let s = self.fill;
                rect_friction_drop(&self.section, s, 0.0, &self.friction_params, mdot, rho, mu)
                    + q * (self.gas_resistance_per_length * (self.length - s))
                    - self.side.sign() * self.capillary_pressure
                    + (g * s) / self.length
            }
        }
    }
}

impl BranchComponent for CapillaryChannel {
    fn type_name(&self) -> &'static str {
        "capillaryChannel"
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

    fn hydraulic_diameter(&self) -> Option<f64> {
        Some(self.hydraulic_diameter)
    }

    fn default_initial_mdot(&self) -> Option<f64> {
        Some(Self::DEFAULT_INITIAL_MDOT)
    }

    fn exact_near_zero_flow(&self) -> bool {
        true
    }

    fn elevation_change(&self) -> f64 {
        self.elevation_change
    }

    // The fill state is owned and advanced by `capillary::CapillaryNetwork`
    // (network-level events), not by `advance_state`; the snapshot lets the
    // transactional adaptive stepping roll the channel back.
    fn snapshot_state(&self) -> Option<ComponentSnapshot> {
        Some(Box::new(CapillarySnapshot {
            fill: self.fill,
            side: self.side,
            status: self.status,
        }))
    }

    fn restore_state(&mut self, snapshot: &(dyn Any + Send + Sync)) {
        if let Some(s) = snapshot.downcast_ref::<CapillarySnapshot>() {
            self.fill = s.fill;
            self.side = s.side;
            self.status = s.status;
        }
    }
}
