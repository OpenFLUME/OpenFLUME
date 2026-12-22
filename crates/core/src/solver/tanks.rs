//! Two-zone (liquid + ullage) tanks.
//!
//! A tank is two internal nodes of one real fluid, its liquid zone L and its
//! ullage U, joined by
//!
//! * a massless flat interface of unit area whose displacement is the change
//!   of the liquid volume, V_L = V_L,0 + x and V_U = V_U,0 − x.  It is an
//!   ordinary [`SolverInterface`] (a diaphragm with no pressure difference):
//!   its row holds P_L = P_U, the volume laws trade volume one for one, both
//!   energy rows carry the boundary work −P·dV/dt, and the upper fill limit
//!   and the empty tank are its hard stops.  This is the FLAT interface of
//!   SINDA/FLUINT twinned tanks;
//! * an exchange block that moves mass and energy across the liquid surface.
//!
//! # The exchange
//!
//! The surface is at the saturation temperature of the ullage pressure,
//! T_s = T_sat(P_U).  Each zone exchanges heat with it,
//!
//! ```text
//!   q_v = h_v·A_i·(T_U − T_s)      (ullage → surface)
//!   q_l = h_l·A_i·(T_L − T_s)      (liquid → surface)
//! ```
//!
//! and the surface energy balance gives the interfacial evaporation rate
//! (condensation when negative), ṁ_i·(h_g,s − h_f,s) = q_v + q_l, with the
//! saturated enthalpies at P_U.  Two complementarity flows keep each zone on
//! its side of the dome:
//!
//! * separation ṁ_b ≥ 0 carries vapor formed in the liquid (bulk boiling,
//!   flashing) to the ullage at h_g(P_L), with x_L ≤ 0 and ṁ_b·x_L = 0;
//! * rain-out ṁ_r ≥ 0 carries condensate formed in the ullage to the liquid
//!   at h_f(P_U), with x_U ≥ 1 and ṁ_r·(x_U − 1) = 0.
//!
//! A third keeps the liquid volume at or above the lower fill limit:
//!
//! * gas ingestion 0 ≤ ṁ_g ≤ ṁ_out carries ullage gas into the liquid
//!   zone's outlets, ṁ_out being the zone's total outflow: ṁ_g = 0 while
//!   V_L > V_min, V_L = V_min while 0 < ṁ_g < ṁ_out, and V_L ≤ V_min only
//!   once the outlets take nothing but gas.  It is the box-constrained
//!   form of the same complementarity, min(ṁ_g, max(ṁ_g − ṁ_out, gap)) = 0
//!   (Facchinei & Pang 2003, §1.4.2, the mixed complementarity problem).
//!
//! While the surface rests on the limit the outlets of the liquid zone
//! draw the ullage through it.  Each outlet carries the fraction
//! φ = ṁ_g/ṁ_out of its flow as the ullage state (h, ρ, T, μ of the
//! ullage) and the rest as the liquid zone's own outflow: the volume the
//! outlets take beyond what the liquid can give is gas.  This is the rule
//! of a phase-selective draw whose node has run out of the requested
//! phase, which feeds its own state (`solver::draw`).  The ullage loses ṁ_g
//! at h_U and the liquid zone gains it, so the gas passes through the
//! liquid zone to its outlets and the pair conserves mass and energy.  The
//! interface row keeps P_L = P_U on the limit.
//!
//! x = (h − h_f(P))/(h_g(P) − h_f(P)) is the *extended* quality, negative for
//! subcooled liquid and above 1 for superheated vapor, so both conditions are
//! continuous through the saturation lines.  Each is a row in the min form
//! min(ṁ, −x_L·m_L/Δt) = 0 (Facchinei & Pang 2003, *Finite-Dimensional
//! Variational Inequalities and Complementarity Problems*, Springer, §1.5,
//! doi:10.1007/b97543), in kg/s: m_L/Δt is the zone's step-start mass over
//! the step, so the second argument is the separation that clears the
//! zone's vapor in one step.  The scale conditions the row and does not
//! move its root.
//!
//! The ullage gains the mass ṁ_i + ṁ_b − ṁ_r − ṁ_g and the energy
//!
//! ```text
//!   E = ṁ_i·h_g,s − q_v + ṁ_b·h_g(P_L) − ṁ_r·h_f(P_U) − ṁ_g·h_U
//! ```
//!
//! and the liquid loses both.  With the surface balance E equals the
//! liquid's own loss ṁ_i·h_f,s + q_l + ṁ_b·h_g − ṁ_r·h_f, but written once
//! for both zones the pair conserves mass and energy exactly at every
//! Newton iterate, as the ±Q pair of a heat exchanger does.
//!
//! With h_l, h_v → ∞ the zones reach T_s, the liquid is saturated and the
//! tank is the homogeneous equilibrium tank of one lumped node.  With
//! h_l = h_v = 0 and no phase change in either zone the zones exchange only
//! boundary work.
//!
//! # Wall bands
//!
//! A wall band is a solid node between two heights with one convection
//! conductor to each zone.  The tank scales the liquid conductor's h by the
//! band's wetted fraction w = (z − z0)/(z1 − z0), held to \[0, 1\], and the
//! ullage conductor's by 1 − w, in the conductor h map, so every consumer
//! of the map (fluid rows, the solid subsystem, the wall-tie gate, the
//! results) sees the same scaled conductance.
//!
//! A band with `condensation` whose wall is below T_s carries a condensing
//! film on its dry part A_dry = (1 − w)·A in place of its ullage
//! conductor: the film takes q_c = h_c·A_dry·(T_s − T_w) into the wall, the
//! vapor gives the film q_s = h_v·A_dry·(T_U − T_s) at the ullage
//! conductor's coefficient h_v, and the condensate ṁ_c = (q_c − q_s)/h_fg
//! drains to the liquid at h_f,s.  The ullage loses q_s + ṁ_c·h_g,s and
//! the liquid gains ṁ_c·h_f,s, which with q_c into the wall closes the
//! energy balance.  The wetted fraction and whether a band condenses are
//! evaluated at the state the kernel is built on, like the areas.
//!
//! The liquid surface area A_i and the level follow the liquid volume
//! through the tank geometry.  They are evaluated at the state the kernel is
//! built on and frozen within the Newton solve, lagged per outer iteration
//! like the conductor h map.

use super::interfaces::{SolverInterface, StopContact};
use super::types::{SolverError, SolverNode, SolverResult, StepState};
use crate::fluids::{FluidModel, FluidModelExt};
use crate::scalar::Scalar;
use crate::schema::{
    CylinderHeads, InterfaceKind, NodeId, SurfaceHeatTransfer, Tank, TankGeometry, TankId,
    TankSteadyResult,
};

/// Distance from a fill limit, as a fraction of the fill range, within which
/// the liquid surface counts as resting on it (the stop row drives the
/// liquid volume to the limit to round-off).
const STOP_TOLERANCE: f64 = 1e-9;

/// Pressure \[Pa\] below which the complementarity scaling of the internal
/// interface takes this floor instead of the initial pressure, as for user
/// interfaces.
const CONTACT_PRESSURE_FLOOR: f64 = 1e5;

/// The geometry of a tank, resolved to numbers.  Every analytic shape is a
/// solid of revolution about the vertical axis, described by its height H
/// and its horizontal section A(z) at height z above the bottom; the
/// liquid volume below z is V(z) = ∫₀ᶻ A, and the liquid surface at level z
/// has area A(z).
#[derive(Debug, Clone)]
pub enum TankShapeData {
    /// Diameter D \[m\]: A(z) = π z (D − z).
    Sphere { diameter: f64 },
    /// Equatorial radius a and vertical semi-axis c \[m\]:
    /// A(z) = π a² z (2c − z)/c².
    Spheroid { a: f64, c: f64 },
    /// Radius r, straight length L and head height e \[m\] (e = 0 for flat
    /// heads): the bottom head A(z) = π r² z (2e − z)/e² on [0, e], π r² on
    /// the straight section, and the mirror image at the top.
    Cylinder { r: f64, length: f64, head: f64 },
    /// `[fill, interfaceArea, level]` points.
    Table { points: Vec<[f64; 3]> },
}

impl TankShapeData {
    fn new(geometry: &TankGeometry, volume: f64) -> Self {
        let pi = std::f64::consts::PI;
        match geometry {
            TankGeometry::Sphere {} => TankShapeData::Sphere {
                diameter: crate::math::cbrt(6.0 * volume / pi),
            },
            TankGeometry::Spheroid { diameter } => {
                let a = diameter / 2.0;
                TankShapeData::Spheroid {
                    a,
                    c: 3.0 * volume / (4.0 * pi * a * a),
                }
            }
            TankGeometry::VerticalCylinder {
                diameter,
                heads,
                head_height,
            } => {
                let r = diameter / 2.0;
                let head = match heads {
                    CylinderHeads::Flat => 0.0,
                    CylinderHeads::Ellipsoidal => head_height.unwrap_or(0.0),
                };
                let section = pi * r * r;
                TankShapeData::Cylinder {
                    r,
                    length: (volume - 4.0 / 3.0 * section * head) / section,
                    head,
                }
            }
            TankGeometry::Table { points } => TankShapeData::Table {
                points: points.clone(),
            },
        }
    }

    /// Height of the tank \[m\]; the largest level of a table.
    fn height(&self) -> f64 {
        match self {
            TankShapeData::Sphere { diameter } => *diameter,
            TankShapeData::Spheroid { c, .. } => 2.0 * c,
            TankShapeData::Cylinder { length, head, .. } => length + 2.0 * head,
            TankShapeData::Table { points } => points.last().map_or(0.0, |p| p[2]),
        }
    }

    /// Horizontal section A(z) \[m²\] of an analytic shape.
    fn section(&self, z: f64) -> f64 {
        let pi = std::f64::consts::PI;
        let z = z.clamp(0.0, self.height());
        match self {
            TankShapeData::Sphere { diameter } => pi * z * (diameter - z),
            TankShapeData::Spheroid { a, c } => pi * a * a * z * (2.0 * c - z) / (c * c),
            TankShapeData::Cylinder { r, length, head } => {
                let full = pi * r * r;
                let cap = |s: f64| full * s * (2.0 * head - s) / (head * head);
                if z < *head {
                    cap(z)
                } else if z > head + length {
                    cap(2.0 * head + length - z)
                } else {
                    full
                }
            }
            TankShapeData::Table { .. } => f64::NAN,
        }
    }

    /// Volume below level z, V(z) \[m³\], of an analytic shape.
    fn volume_below(&self, z: f64) -> f64 {
        let pi = std::f64::consts::PI;
        let z = z.clamp(0.0, self.height());
        match self {
            TankShapeData::Sphere { diameter } => pi * z * z * (1.5 * diameter - z) / 3.0,
            TankShapeData::Spheroid { a, c } => {
                pi * a * a * (c * z * z - z * z * z / 3.0) / (c * c)
            }
            TankShapeData::Cylinder { r, length, head } => {
                let full = pi * r * r;
                let cap = |s: f64| full * (head * s * s - s * s * s / 3.0) / (head * head);
                let head_volume = 2.0 / 3.0 * full * head;
                if z < *head {
                    cap(z)
                } else if z > head + length {
                    2.0 * head_volume + full * length - cap(2.0 * head + length - z)
                } else {
                    head_volume + full * (z - head)
                }
            }
            TankShapeData::Table { .. } => f64::NAN,
        }
    }

    /// Level z \[m\] of liquid volume `v` (fill `fill`): the root of V(z) = v
    /// on [0, H] by Newton's method on dV/dz = A(z), safeguarded by
    /// bisection.  V is monotone on [0, H], so the bracket holds the one
    /// root.  A table interpolates its level column.
    fn level(&self, fill: f64, v: f64) -> f64 {
        if let TankShapeData::Table { points } = self {
            return table_column(points, fill, 2);
        }
        let h = self.height();
        let v = v.clamp(0.0, self.volume_below(h));
        let (mut lo, mut hi) = (0.0, h);
        let mut z = 0.5 * h;
        for _ in 0..200 {
            let f = self.volume_below(z) - v;
            if f > 0.0 {
                hi = z;
            } else {
                lo = z;
            }
            let slope = self.section(z);
            let mut next = if slope > 0.0 { z - f / slope } else { f64::NAN };
            if !(next > lo && next < hi) {
                next = 0.5 * (lo + hi);
            }
            if (next - z).abs() <= 4.0 * f64::EPSILON * h {
                return next;
            }
            z = next;
        }
        z
    }

    /// Area of the liquid surface \[m²\] at fill `fill` and level `z`.
    fn surface(&self, fill: f64, z: f64) -> f64 {
        match self {
            TankShapeData::Table { points } => table_column(points, fill, 1),
            _ => self.section(z),
        }
    }
}

/// A tank with its resolved numbers and node indices.
#[derive(Debug, Clone)]
pub struct SolverTank {
    pub id: TankId,
    pub liquid: usize,
    pub ullage: usize,
    /// Index of its internal interface in `SolverContext::interfaces`.
    pub iface: usize,
    /// Tank volume \[m³\].
    pub volume: f64,
    /// Liquid volume at t = 0 \[m³\].
    pub liquid_volume0: f64,
    /// Interface displacement at the lower fill limit \[m³\].
    pub x_lower: f64,
    pub shape: TankShapeData,
    /// Liquid-side and vapor-side surface coefficients \[W/(m²·K)\].
    pub h_liquid: f64,
    pub h_vapor: f64,
    /// Acceleration along the axis \[m/s²\], and its schedule.
    pub acceleration: f64,
    pub acceleration_schedule: Option<Vec<[f64; 2]>>,
    pub bands: Vec<SolverBand>,
}

/// A wall band with its resolved indices.
#[derive(Debug, Clone)]
pub struct SolverBand {
    /// Index into `SolverContext::solid_nodes`.
    pub solid: usize,
    /// Bottom and top of the band above the tank bottom \[m\].
    pub z: [f64; 2],
    /// Indices into `SolverContext::conductors`.
    pub liquid_conductor: usize,
    pub ullage_conductor: usize,
    /// Film condensation coefficient \[W/(m²·K)\].
    pub condensation: Option<f64>,
}

/// The condensing film of one band at the state the kernel is built on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Film {
    /// Film-to-wall and vapor-to-film conductances h·A_dry \[W/K\].
    pub g_wall: f64,
    pub g_vapor: f64,
    /// Wall temperature \[K\].
    pub t_wall: f64,
}

impl SolverTank {
    /// Acceleration along the axis at time `t` \[m/s²\]; the constant when
    /// the tank has no schedule or the solve no time.
    pub fn acceleration_at(&self, t: Option<f64>) -> f64 {
        match (&self.acceleration_schedule, t) {
            (Some(s), Some(t)) => crate::components::interpolate_schedule(s, t),
            _ => self.acceleration,
        }
    }

    /// The liquid head at the tank bottom, ρ·a·z \[Pa\], at liquid density
    /// `rho` and liquid volume `v_l` in the evaluation scalar.  The level
    /// moves with the volume as dz/dV = 1/A(z), so on the dual path the
    /// head carries the slope of the level along the interface column.
    pub(crate) fn head<S: Scalar>(&self, rho: S, v_l: S, acceleration: f64) -> S {
        let fill = v_l.value() / self.volume;
        let z = self.level(fill);
        let z = if S::HAS_DERIVATIVE {
            let area = self.interface_area(fill);
            let slope = if area > 0.0 { 1.0 / area } else { 0.0 };
            S::constant(z) + (v_l - v_l.value()) * slope
        } else {
            S::constant(z)
        };
        rho * z * acceleration
    }

    /// Liquid volume fraction at interface displacement `x`.
    pub fn fill_at(&self, x: f64) -> f64 {
        (self.liquid_volume0 + x) / self.volume
    }

    /// Liquid volume fraction in `state`.
    pub fn fill(&self, state: &StepState) -> f64 {
        self.fill_at(state.iface_x[self.iface])
    }

    /// Liquid level above the tank bottom \[m\] at liquid volume fraction
    /// `fill`.
    pub fn level(&self, fill: f64) -> f64 {
        self.shape.level(fill, fill * self.volume)
    }

    /// Area of the liquid surface \[m²\] at liquid volume fraction `fill`.
    pub fn interface_area(&self, fill: f64) -> f64 {
        self.shape.surface(fill, self.level(fill))
    }

    /// Height of the tank \[m\].
    pub fn height(&self) -> f64 {
        self.shape.height()
    }

    /// The wetted fraction of `band` at liquid volume fraction `fill`.
    pub fn wetted(&self, band: &SolverBand, fill: f64) -> f64 {
        let [z0, z1] = band.z;
        ((self.level(fill) - z0) / (z1 - z0)).clamp(0.0, 1.0)
    }

    /// The surface temperature at `state` \[K\]; NaN when it has none.
    fn surface_temperature(&self, fluid: &dyn FluidModel, state: &StepState) -> f64 {
        fluid
            .saturation(state.node_p[self.ullage])
            .map_or(f64::NAN, |s| s.tsat)
    }

    /// The condensing films of the bands at `state`: a band condenses while
    /// it has a film law and its wall is below the surface temperature.
    /// `None` for a band without a film.
    pub(crate) fn films(
        &self,
        ctx: &super::types::SolverContext,
        state: &StepState,
    ) -> Vec<Option<Film>> {
        let t_s = self.surface_temperature(&*ctx.node_fluid[self.ullage], state);
        let fill = self.fill(state);
        self.bands
            .iter()
            .map(|band| {
                let h_c = band.condensation?;
                let t_wall = state.solid_t[band.solid];
                if !(t_wall < t_s) {
                    return None;
                }
                let cond = &ctx.conductors[band.ullage_conductor];
                let dry = (1.0 - self.wetted(band, fill)) * cond.area();
                Some(Film {
                    g_wall: h_c * dry,
                    g_vapor: cond.literal_h().unwrap_or(0.0) * dry,
                    t_wall,
                })
            })
            .collect()
    }
}

/// Scale the h of every wall-band conductor in `map` by its band's wetted
/// (liquid) or dry (ullage) fraction at `state`; an ullage conductor whose
/// band carries a condensing film gets 0, the film taking its place.
pub(crate) fn scale_band_conductors(
    ctx: &super::types::SolverContext,
    state: &StepState,
    map: &mut [Option<f64>],
) {
    for tank in &ctx.tanks {
        if tank.bands.is_empty() {
            continue;
        }
        let fill = tank.fill(state);
        let films = tank.films(ctx, state);
        for (band, film) in tank.bands.iter().zip(films) {
            let w = tank.wetted(band, fill);
            if let Some(h) = map[band.liquid_conductor].as_mut() {
                *h *= w;
            }
            if let Some(h) = map[band.ullage_conductor].as_mut() {
                *h *= if film.is_some() { 0.0 } else { 1.0 - w };
            }
        }
    }
}

/// Linear interpolation of column `col` of a `[fill, …]` table in its fill
/// column, held at its ends.
fn table_column(points: &[[f64; 3]], fill: f64, col: usize) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    if fill <= first[0] {
        return first[col];
    }
    for w in points.windows(2) {
        let (f0, f1) = (w[0][0], w[1][0]);
        if fill <= f1 {
            return w[0][col] + (w[1][col] - w[0][col]) * (fill - f0) / (f1 - f0);
        }
    }
    points.last().map_or(0.0, |p| p[col])
}

/// The internal interfaces and the resolved tanks.  The interfaces are
/// appended to the user interfaces; `first_iface` is their count.
pub fn build_tanks(
    tanks: &[Tank],
    nodes: &[SolverNode],
    node_index: &std::collections::HashMap<NodeId, usize>,
    node_fluid: &[crate::components::SharedFluid],
    solid_index: &std::collections::HashMap<NodeId, usize>,
    conductors: &[super::types::ConductorEntry],
    first_iface: usize,
) -> SolverResult<(Vec<SolverTank>, Vec<SolverInterface>)> {
    let mut out = Vec::with_capacity(tanks.len());
    let mut ifaces = Vec::with_capacity(tanks.len());
    for (k, tank) in tanks.iter().enumerate() {
        let idx = |id: &NodeId| {
            node_index
                .get(id)
                .copied()
                .ok_or(SolverError::Invariant("tank zone is not a node"))
        };
        let liquid = idx(&tank.liquid)?;
        let ullage = idx(&tank.ullage)?;
        let v_l = nodes[liquid].volume;
        let v_u = nodes[ullage].volume;
        let volume = v_l + v_u;
        let [lo, hi] = tank.fill_limits;
        // The interface stops at the empty tank; gas ingestion holds the
        // liquid volume at the lower fill limit above it.
        let x_lower = lo * volume - v_l;
        let x_min = -v_l;
        let x_max = hi * volume - v_l;
        let p_ref = CONTACT_PRESSURE_FLOOR.max(nodes[ullage].pressure.unwrap_or(0.0));
        let stiffness = zone_stiffness(&*node_fluid[liquid], &nodes[liquid])
            + zone_stiffness(&*node_fluid[ullage], &nodes[ullage]);
        ifaces.push(SolverInterface {
            id: tank.id.as_str().into(),
            kind: InterfaceKind::Diaphragm,
            from_idx: liquid,
            to_idx: ullage,
            area: 1.0,
            mass: 0.0,
            spring_rate: 0.0,
            preload: 0.0,
            pressure_difference: 0.0,
            damping: 0.0,
            friction_force: 0.0,
            friction_velocity: super::interfaces::DEFAULT_FRICTION_VELOCITY,
            x0: 0.0,
            v0: 0.0,
            x_min,
            x_max,
            contact_stiffness: p_ref / (x_max - x_min) + stiffness,
            tank: Some(k),
        });
        let coefficient = |side: &SurfaceHeatTransfer| match side {
            SurfaceHeatTransfer::Constant { h } => *h,
        };
        out.push(SolverTank {
            id: tank.id.clone(),
            liquid,
            ullage,
            iface: first_iface + k,
            volume,
            liquid_volume0: v_l,
            x_lower,
            shape: TankShapeData::new(&tank.geometry, volume),
            h_liquid: coefficient(&tank.interface.liquid_side),
            h_vapor: coefficient(&tank.interface.vapor_side),
            // Without a constant the schedule's first value stands for it
            // where a solve has no time (the schedule holds its end values).
            acceleration: match (tank.acceleration, tank.acceleration_schedule.as_deref()) {
                (Some(a), _) => a,
                (None, Some([first, ..])) => first[1],
                (None, _) => return Err(SolverError::Invariant("tank without an acceleration")),
            },
            acceleration_schedule: tank.acceleration_schedule.clone(),
            bands: tank
                .wall_bands
                .iter()
                .map(|b| {
                    let conductor =
                        |id: &crate::schema::ConductorId| {
                            conductors.iter().position(|c| &c.id == id).ok_or(
                                SolverError::Invariant("wall band conductor is not a conductor"),
                            )
                        };
                    Ok(SolverBand {
                        solid: solid_index
                            .get(&b.solid)
                            .copied()
                            .ok_or(SolverError::Invariant("wall band solid is not a solid"))?,
                        z: b.z,
                        liquid_conductor: conductor(&b.liquid_conductor)?,
                        ullage_conductor: conductor(&b.ullage_conductor)?,
                        condensation: b.condensation.as_ref().map(|c| c.h),
                    })
                })
                .collect::<SolverResult<_>>()?,
        });
    }
    Ok((out, ifaces))
}

/// −∂P/∂V \[Pa/m³\] of a zone at fixed mass and enthalpy, ρ/(V·∂ρ/∂P|h), at
/// its initial state: how hard the zone resists the liquid surface.  It
/// adds to the complementarity scale of the tank's interface, as the
/// spring rate does for a user interface, so a trial point x − φ/K is close
/// to one Newton step of the free row; 0 when the initial state has no
/// such derivative.
fn zone_stiffness(fluid: &dyn FluidModel, node: &SolverNode) -> f64 {
    let p = node.pressure.unwrap_or(CONTACT_PRESSURE_FLOOR);
    let h = match (node.quality, node.temperature) {
        (Some(q), _) => fluid.enthalpy_pq(p, q),
        (None, Some(t)) => fluid.enthalpy_pt(p, t),
        (None, None) => return 0.0,
    };
    let Ok(h) = h else { return 0.0 };
    match (fluid.state_ph(p, h), fluid.derivatives_ph(p, h)) {
        (Ok(st), Ok(d)) if d.drho_dp_h > 0.0 && node.volume > 0.0 => {
            st.rho / (node.volume * d.drho_dp_h)
        }
        _ => 0.0,
    }
}

/// The saturation state at one pressure in the evaluation scalar: on the
/// dual path the values carry the slopes of the saturation curve.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Saturation<S> {
    pub t: S,
    pub hf: S,
    pub hg: S,
}

/// [`Saturation`] of `fluid` at `p`.  Fails at and above the critical
/// pressure, where the tank has no liquid surface.
pub(crate) fn saturation_at<S: Scalar>(
    fluid: &dyn FluidModel,
    tank: &TankId,
    p: S,
) -> SolverResult<Saturation<S>> {
    let pv = p.value();
    if !(pv < fluid.critical_pressure()) {
        return Err(SolverError::TankSupercritical {
            tank: tank.clone(),
            p: pv,
        });
    }
    let sat = fluid.saturation(pv)?;
    if !S::HAS_DERIVATIVE {
        return Ok(Saturation {
            t: S::constant(sat.tsat),
            hf: S::constant(sat.hf),
            hg: S::constant(sat.hg),
        });
    }
    let d = fluid.saturation_derivatives(pv)?;
    let dp = p - pv;
    Ok(Saturation {
        t: S::constant(sat.tsat) + dp * d.dtsat,
        hf: S::constant(sat.hf) + dp * d.dhf,
        hg: S::constant(sat.hg) + dp * d.dhg,
    })
}

/// The zone states one exchange evaluation reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZoneStates<S> {
    pub p_liquid: S,
    pub h_liquid: S,
    pub t_liquid: S,
    pub p_ullage: S,
    pub h_ullage: S,
    pub t_ullage: S,
    /// Separation, rain-out and gas-ingestion flows \[kg/s\].
    pub separation: S,
    pub rain_out: S,
    pub ingestion: S,
}

/// The exchange of one tank at an iterate.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TankExchange<S> {
    /// Surface temperature \[K\].
    pub t_surface: S,
    /// Heat from the liquid and from the ullage to the surface \[W\].
    pub q_liquid: S,
    pub q_vapor: S,
    /// Interfacial evaporation (+) or condensation (−) \[kg/s\].
    pub evaporation: S,
    /// Mass into the ullage, out of the liquid \[kg/s\].
    pub mass: S,
    /// Energy into the ullage, out of the liquid \[W\].
    pub energy: S,
    /// Extended qualities of the two zones \[-\].
    pub x_liquid: S,
    pub x_ullage: S,
    /// Wall-film condensate into the liquid \[kg/s\], the energy the
    /// ullage gives the films (q_s + ṁ_c·h_g,s) and the liquid takes from
    /// them (ṁ_c·h_f,s) \[W\], and the film heat into the walls \[W\].
    pub film_mass: S,
    pub film_energy_ullage: S,
    pub film_energy_liquid: S,
    pub film_heat: S,
}

impl<S: Scalar> TankExchange<S> {
    /// Mass and energy into the ullage \[kg/s, W\].
    pub(crate) fn ullage_terms(&self) -> (S, S) {
        (
            self.mass - self.film_mass,
            self.energy - self.film_energy_ullage,
        )
    }

    /// Mass and energy into the liquid zone \[kg/s, W\].
    pub(crate) fn liquid_terms(&self) -> (S, S) {
        (
            self.film_mass - self.mass,
            self.film_energy_liquid - self.energy,
        )
    }
}

impl SolverTank {
    /// The exchange at zone states `z` with surface area `area` \[m²\] and
    /// the condensing films `films`.
    pub(crate) fn exchange<S: Scalar>(
        &self,
        fluid: &dyn FluidModel,
        area: f64,
        films: &[Option<Film>],
        z: &ZoneStates<S>,
    ) -> SolverResult<TankExchange<S>> {
        let sat_u = saturation_at(fluid, &self.id, z.p_ullage)?;
        let sat_l = saturation_at(fluid, &self.id, z.p_liquid)?;
        let t_s = sat_u.t;
        let q_vapor = (z.t_ullage - t_s) * (self.h_vapor * area);
        let q_liquid = (z.t_liquid - t_s) * (self.h_liquid * area);
        let evaporation = (q_vapor + q_liquid) / (sat_u.hg - sat_u.hf);
        let mass = evaporation + z.separation - z.rain_out - z.ingestion;
        let energy = evaporation * sat_u.hg - q_vapor + z.separation * sat_l.hg
            - z.rain_out * sat_u.hf
            - z.ingestion * z.h_ullage;
        let mut film_heat = S::constant(0.0);
        let mut film_sensible = S::constant(0.0);
        for film in films.iter().flatten() {
            film_heat += (t_s - film.t_wall) * film.g_wall;
            film_sensible += (z.t_ullage - t_s) * film.g_vapor;
        }
        let film_mass = (film_heat - film_sensible) / (sat_u.hg - sat_u.hf);
        Ok(TankExchange {
            film_mass,
            film_energy_ullage: film_sensible + film_mass * sat_u.hg,
            film_energy_liquid: film_mass * sat_u.hf,
            film_heat,
            t_surface: t_s,
            q_liquid,
            q_vapor,
            evaporation,
            mass,
            energy,
            x_liquid: (z.h_liquid - sat_l.hf) / (sat_l.hg - sat_l.hf),
            x_ullage: (z.h_ullage - sat_u.hf) / (sat_u.hg - sat_u.hf),
        })
    }
}

/// The complementarity row min(flow, gap·scale) \[kg/s\], with the branch
/// chosen by value (the semismooth Newton step of the min form).
pub(crate) fn ncp_row<S: Scalar>(flow: S, gap: S, scale: f64) -> S {
    let other = gap * scale;
    if flow.value() <= other.value() {
        flow
    } else {
        other
    }
}

/// The box-constrained complementarity row min(flow, max(flow − upper,
/// gap·scale)) \[kg/s\] for 0 ≤ flow ≤ upper, branches chosen by value.
pub(crate) fn box_ncp_row<S: Scalar>(flow: S, upper: S, gap: S, scale: f64) -> S {
    let other = gap * scale;
    let above = flow - upper;
    let inner = if above.value() >= other.value() {
        above
    } else {
        other
    };
    if flow.value() <= inner.value() {
        flow
    } else {
        inner
    }
}

/// The reported state of every tank at `state`.
pub fn tank_reports(
    ctx: &super::types::SolverContext,
    state: &StepState,
    t: Option<f64>,
) -> SolverResult<Vec<(TankId, TankSteadyResult)>> {
    ctx.tanks
        .iter()
        .enumerate()
        .map(|(k, tank)| {
            let (l, u) = (tank.liquid, tank.ullage);
            let [separation, rain_out, ingestion] = state.tank_flows[k];
            let zones = ZoneStates {
                p_liquid: state.node_p[l],
                h_liquid: state.h_or_nan(l),
                t_liquid: state.node_t[l],
                p_ullage: state.node_p[u],
                h_ullage: state.h_or_nan(u),
                t_ullage: state.node_t[u],
                separation,
                rain_out,
                ingestion,
            };
            let area = tank.interface_area(tank.fill(state));
            let films = tank.films(ctx, state);
            let exchange = tank.exchange(&*ctx.node_fluid[l], area, &films, &zones)?;
            let itf = &ctx.interfaces[tank.iface];
            let contact = tank.contact(itf, state.iface_x[tank.iface]);
            Ok((
                tank.id.clone(),
                tank_report(tank, state, &exchange, state.tank_flows[k], contact, t),
            ))
        })
        .collect()
}

/// The reported state of `tank` at `state`, with `exchange` the exchange
/// its zones are at.
fn tank_report(
    tank: &SolverTank,
    state: &StepState,
    exchange: &TankExchange<f64>,
    [separation, rain_out, ingestion]: [f64; super::dof_map::TANK_FLOWS],
    contact: StopContact,
    t: Option<f64>,
) -> TankSteadyResult {
    let fill = tank.fill(state);
    let acceleration = tank.acceleration_at(t);
    let v_l = fill * tank.volume;
    TankSteadyResult {
        fill_fraction: fill,
        level: tank.level(fill),
        interface_area: tank.interface_area(fill),
        surface_temperature: exchange.t_surface,
        evaporation_rate: exchange.evaporation,
        separation_rate: separation,
        rain_out_rate: rain_out,
        gas_ingestion_rate: ingestion,
        q_liquid_side: exchange.q_liquid,
        q_vapor_side: exchange.q_vapor,
        acceleration,
        liquid_head: tank.head(state.node_rho[tank.liquid], v_l, acceleration),
        wall_condensation_rate: exchange.film_mass,
        wall_film_heat: exchange.film_heat,
        liquid_depleted: contact == StopContact::Min,
        liquid_full: contact == StopContact::Max,
    }
}

impl SolverTank {
    /// Whether the liquid surface rests on a fill limit at interface
    /// displacement `x`; `itf` is the tank's interface.
    pub(crate) fn contact(&self, itf: &SolverInterface, x: f64) -> StopContact {
        let tol = STOP_TOLERANCE * (itf.x_max - self.x_lower);
        if x - self.x_lower <= tol {
            StopContact::Min
        } else if (x - itf.x_max).abs() <= tol {
            StopContact::Max
        } else {
            StopContact::Free
        }
    }
}
