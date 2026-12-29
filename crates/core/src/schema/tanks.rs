//! Two-zone (liquid + ullage) non-equilibrium tanks.
//!
//! A tank pairs two ordinary internal fluid nodes, its `liquid` of one real
//! fluid and its `ullage` of the same fluid or of a `realMixture` of it and
//! a non-condensable gas.  A massless flat interface between them keeps
//! P_liquid = P_ullage and trades volume one for one, so the tank volume is
//! the sum of the two node volumes at t = 0.  Mass and energy cross the
//! liquid surface by interfacial evaporation or condensation, by separation
//! of vapor formed in the liquid (bulk boiling, flashing) and by rain-out of
//! condensate formed in the ullage.  This is the twinned tank of
//! SINDA/FLUINT (C&R Technologies, *SINDA/FLUINT User's Manual*, twinned
//! tanks with a FLAT interface).

use serde::{Deserialize, Serialize};

use super::ids::{ConductorId, NodeId, TankId};

/// The model of a tank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TankKind {
    /// A liquid zone and an ullage zone, each lumped, with the liquid
    /// surface at saturation.
    #[default]
    TwoZone,
}

impl TankKind {
    /// Every tank kind, in schema order.
    pub const ALL: [TankKind; 1] = [TankKind::TwoZone];

    /// The persisted `type` string.
    pub const fn as_str(self) -> &'static str {
        match self {
            TankKind::TwoZone => "twoZone",
        }
    }

    /// The kind with persisted name `name`.
    pub fn from_name(name: &str) -> Option<TankKind> {
        TankKind::ALL.into_iter().find(|k| k.as_str() == name)
    }
}

/// The shape of a tank's geometry record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TankShape {
    Sphere,
    Spheroid,
    VerticalCylinder,
    Table,
}

impl TankShape {
    /// Every shape, in schema order.
    pub const ALL: [TankShape; 4] = [
        TankShape::Sphere,
        TankShape::Spheroid,
        TankShape::VerticalCylinder,
        TankShape::Table,
    ];

    /// The persisted `shape` string.
    pub const fn as_str(self) -> &'static str {
        match self {
            TankShape::Sphere => "sphere",
            TankShape::Spheroid => "spheroid",
            TankShape::VerticalCylinder => "verticalCylinder",
            TankShape::Table => "table",
        }
    }
}

/// The head shape of a vertical cylinder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CylinderHeads {
    #[default]
    Flat,
    /// Half-ellipsoids of revolution of height `headHeight` (2:1 heads
    /// have a head height of a quarter of the diameter).
    Ellipsoidal,
}

impl CylinderHeads {
    /// Every head shape, in schema order.
    pub const ALL: [CylinderHeads; 2] = [CylinderHeads::Flat, CylinderHeads::Ellipsoidal];

    /// The persisted `heads` string.
    pub const fn as_str(self) -> &'static str {
        match self {
            CylinderHeads::Flat => "flat",
            CylinderHeads::Ellipsoidal => "ellipsoidal",
        }
    }
}

/// The geometry of a tank.  The tank volume is the sum of its two node
/// volumes; the geometry gives the shape that volume fills, from which the
/// liquid level and the liquid surface area follow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "camelCase", deny_unknown_fields)]
pub enum TankGeometry {
    /// A sphere of the tank volume.
    Sphere {},
    /// A spheroid with a vertical axis of revolution and equatorial
    /// diameter `diameter` \[m\]; its height is the one that holds the tank
    /// volume, 6V/(πD²).
    #[serde(rename_all = "camelCase")]
    Spheroid { diameter: f64 },
    /// A vertical circular cylinder of inner diameter `diameter` \[m\] with
    /// flat or ellipsoidal heads; the length of its straight section is the
    /// one that holds the tank volume.
    #[serde(rename_all = "camelCase")]
    VerticalCylinder {
        diameter: f64,
        #[serde(default)]
        heads: CylinderHeads,
        /// Height of each ellipsoidal head \[m\]; ellipsoidal heads only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        head_height: Option<f64>,
    },
    /// The liquid surface area \[m²\] and the liquid level above the tank
    /// bottom \[m\] against the liquid volume fraction,
    /// `[[fill, interfaceArea, level], …]` with fill strictly increasing
    /// over \[0, 1\] and level not decreasing; linear in between.
    #[serde(rename_all = "camelCase")]
    Table { points: Vec<[f64; 3]> },
}

impl TankGeometry {
    pub fn shape(&self) -> TankShape {
        match self {
            TankGeometry::Sphere {} => TankShape::Sphere,
            TankGeometry::Spheroid { .. } => TankShape::Spheroid,
            TankGeometry::VerticalCylinder { .. } => TankShape::VerticalCylinder,
            TankGeometry::Table { .. } => TankShape::Table,
        }
    }
}

/// The heat-transfer law of one side of the liquid surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "law", rename_all = "camelCase", deny_unknown_fields)]
pub enum SurfaceHeatTransfer {
    /// A constant heat-transfer coefficient `h` \[W/(m²·K)\] between the zone
    /// and the surface.
    Constant { h: f64 },
    /// Natural convection between the zone and the surface as a horizontal
    /// plate, at the tank's acceleration, with the zone's properties at the
    /// film temperature (Lienhard & Lienhard, *A Heat Transfer Textbook*,
    /// 6th ed., 2024, §8.4, eqs. 8.35, 8.37 and 8.39).  It has no
    /// parameters; the surface needs an analytic geometry, whose circle
    /// gives the length scales.
    NaturalConvection {},
}

/// The name of a [`SurfaceHeatTransfer`] law.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceLaw {
    Constant,
    NaturalConvection,
}

impl SurfaceLaw {
    /// Every law, in schema order.
    pub const ALL: [SurfaceLaw; 2] = [SurfaceLaw::Constant, SurfaceLaw::NaturalConvection];

    /// The persisted `law` string.
    pub const fn as_str(self) -> &'static str {
        match self {
            SurfaceLaw::Constant => "constant",
            SurfaceLaw::NaturalConvection => "naturalConvection",
        }
    }
}

impl SurfaceHeatTransfer {
    pub fn law(&self) -> SurfaceLaw {
        match self {
            SurfaceHeatTransfer::Constant { .. } => SurfaceLaw::Constant,
            SurfaceHeatTransfer::NaturalConvection {} => SurfaceLaw::NaturalConvection,
        }
    }
}

/// Diffusion of the condensable vapor through the non-condensable gas of a
/// `realMixture` ullage at the liquid surface: a stagnant film of
/// thickness `film_thickness` \[m\] over the surface, across which the
/// vapor diffuses with the product `rho_d12` \[kg/(m·s)\] of the density
/// and the binary diffusion coefficient, and the gas does not move.  The
/// product is the input because dilute-gas kinetic theory makes ρD₁₂
/// independent of density, so the film conductance ρD₁₂/δ stays fixed as
/// the ullage expands.  Neither has a default: ρD₁₂ depends on the gas
/// pair and the temperature, and the film thickness is empirical.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SurfaceMassTransfer {
    #[serde(rename = "rhoD12")]
    pub rho_d12: f64,
    pub film_thickness: f64,
}

/// Heat and mass transfer between each zone and the liquid surface.  The
/// surface is at the saturation temperature of the vapor pressure over it:
/// the ullage pressure in a tank of one fluid, the vapor's partial pressure
/// at the surface with a non-condensable gas in the ullage.  There is no
/// default: interfacial coefficients are empirical and case-dependent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TankInterfaceTransfer {
    pub liquid_side: SurfaceHeatTransfer,
    pub vapor_side: SurfaceHeatTransfer,
    /// Required when the ullage is a `realMixture`, refused otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_transfer: Option<SurfaceMassTransfer>,
}

/// How vapor formed in the liquid zone and condensate formed in the ullage
/// reach the other zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TankSeparation {
    /// Within the step: the liquid zone stays at or below saturated liquid
    /// and the ullage at or above saturated vapor.
    #[default]
    Instant,
}

impl TankSeparation {
    /// Every separation model, in schema order.
    pub const ALL: [TankSeparation; 1] = [TankSeparation::Instant];

    /// The persisted string.
    pub const fn as_str(self) -> &'static str {
        match self {
            TankSeparation::Instant => "instant",
        }
    }
}

/// Film condensation on the dry part of a wall band.  While the band's
/// wall is below the surface temperature T_s, ullage vapor condenses on
/// the dry wall through a film of coefficient `h` \[W/(m²·K)\]: the film
/// takes q_c = h·A_dry·(T_s − T_w) into the wall, the vapor gives the film
/// its sensible heat q_s = h_v·A_dry·(T_U − T_s) through the band's ullage
/// conductor coefficient h_v, and the condensate (q_c − q_s)/h_fg drains
/// to the liquid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WallCondensation {
    pub h: f64,
}

/// A band of tank wall between two heights.  Its two convection
/// conductors tie the band's solid node to the liquid and to the ullage;
/// the tank scales their areas by the band's wetted fraction
/// (z_level − z0)/(z1 − z0), held to \[0, 1\], and its complement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WallBand {
    /// The wall's solid node.
    pub solid: NodeId,
    /// Heights of the band's bottom and top above the tank bottom \[m\].
    pub z: [f64; 2],
    /// Convection conductor between the solid and the liquid zone, at the
    /// area of the whole band.
    pub liquid_conductor: ConductorId,
    /// Convection conductor between the solid and the ullage, at the area
    /// of the whole band.
    pub ullage_conductor: ConductorId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condensation: Option<WallCondensation>,
}

/// A two-zone tank over two internal nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tank {
    pub id: TankId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Serialised as `type`.
    #[serde(rename = "type")]
    pub kind: TankKind,
    /// The liquid zone: an internal realFluid node.
    pub liquid: NodeId,
    /// The ullage: an internal node of the same fluid, or of a two-component
    /// `realMixture` of it and a non-condensable gas.
    pub ullage: NodeId,
    pub geometry: TankGeometry,
    /// Liquid volume fractions `[min, max]` at which the liquid surface
    /// reaches the tank's stops; 0 < min < initial fill < max < 1.
    pub fill_limits: [f64; 2],
    pub interface: TankInterfaceTransfer,
    #[serde(default)]
    pub separation: TankSeparation,
    /// Acceleration along the tank axis, bottom to top \[m/s²\]: the body
    /// force that settles the liquid and sets its head at the bottom of the
    /// tank.  It has no default: a tank needs this or
    /// `accelerationSchedule` (validation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceleration: Option<f64>,
    /// `[[time, acceleration], …]` \[s, m/s²\], overriding `acceleration`
    /// (flight acceleration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceleration_schedule: Option<Vec<super::param::Pair>>,
    /// Wall bands whose conductors follow the liquid level.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wall_bands: Vec<WallBand>,
    /// Canvas position of the tank glyph in pixels; absent means around
    /// its two nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
}
