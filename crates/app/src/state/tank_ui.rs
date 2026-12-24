//! The pure half of the two-zone tank editor: the entry a new tank needs,
//! the record and zone nodes it creates, the cascade when its nodes, wall
//! solids or band conductors go away, copies that follow copied nodes, the
//! canvas wall-band pick and the level readout of a run.
//!
//! A tank's fill limits, interfacial coefficients and acceleration have no
//! defaults: the coefficients are empirical and case-dependent, and the
//! acceleration depends on the vehicle.  The editor asks for them when the
//! tank is created and never fills them in itself.

use std::collections::{HashMap, HashSet};

use openflume_core::schema::{
    ConductorId, ConductorType, CylinderHeads, NetworkConfig, NodeId, SolidKind,
    SurfaceHeatTransfer, Tank, TankGeometry, TankId, TankInterfaceTransfer, TankKind,
    TankSeparation, TankShape, WallBand,
};

use super::ids::create_id;
use super::solve::SolveOutput;
use super::units::{QuantityKind, UnitPreferences, convert_to_si};

/// The display name of a tank kind.
pub fn tank_kind_label(kind: TankKind) -> &'static str {
    match kind {
        TankKind::TwoZone => "Two-zone tank",
    }
}

/// The display name of a tank shape.
pub fn shape_label(shape: TankShape) -> &'static str {
    match shape {
        TankShape::Sphere => "Sphere",
        TankShape::Spheroid => "Spheroid",
        TankShape::VerticalCylinder => "Vertical cylinder",
        TankShape::Table => "Table",
    }
}

/// The display name of a head shape.
pub fn heads_label(heads: CylinderHeads) -> &'static str {
    match heads {
        CylinderHeads::Flat => "Flat",
        CylinderHeads::Ellipsoidal => "Ellipsoidal",
    }
}

/// The display name of a separation model.
pub fn separation_label(separation: TankSeparation) -> &'static str {
    match separation {
        TankSeparation::Instant => "Instant",
    }
}

/// The message for a click on something other than a solid node while a
/// wall band waits for its solid.
pub const PICK_A_SOLID: &str = "Click the solid node of the tank wall";

/// The message for a click on something other than a conductor while a
/// wall band waits for one of its conductors.
pub const PICK_A_CONDUCTOR: &str = "Click the convection conductor of the wall band";

/// The values a new tank needs and the editor does not choose: the fill
/// limits `[min, max]`, the constant heat-transfer coefficients of the
/// two sides of the liquid surface \[W/(m²·K)\] and the acceleration along
/// the tank axis \[m/s²\].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TankEntry {
    pub fill_limits: [f64; 2],
    pub liquid_h: f64,
    pub vapor_h: f64,
    pub acceleration: f64,
}

/// The new-tank form as typed: fill fractions, the coefficients in the
/// display unit of a heat-transfer coefficient, and the acceleration in
/// m/s².
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TankDraft {
    pub min_fill: String,
    pub max_fill: String,
    pub liquid_h: String,
    pub vapor_h: String,
    pub acceleration: String,
}

impl TankDraft {
    /// The entry in SI, or the first field that is not a finite number.
    /// Ranges are left to the tank's validation, which reports them on its
    /// panel.
    pub fn parse(&self, units: &UnitPreferences) -> Result<TankEntry, String> {
        let unit = units.get(QuantityKind::HeatTransferCoeff);
        let h = |v: f64| convert_to_si(QuantityKind::HeatTransferCoeff, v, unit);
        let num = |text: &str, name: &str| {
            text.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("Enter the {name}"))
        };
        Ok(TankEntry {
            fill_limits: [
                num(&self.min_fill, "lower fill limit")?,
                num(&self.max_fill, "upper fill limit")?,
            ],
            liquid_h: h(num(&self.liquid_h, "liquid-side h")?),
            vapor_h: h(num(&self.vapor_h, "vapor-side h")?),
            acceleration: num(&self.acceleration, "acceleration")?,
        })
    }
}

/// A two-zone tank `id` over `liquid` and `ullage`: a sphere with instant
/// separation, the entry's acceleration and no wall bands.
pub fn new_tank(id: &str, liquid: &str, ullage: &str, entry: TankEntry) -> Tank {
    Tank {
        id: id.into(),
        label: None,
        kind: TankKind::TwoZone,
        liquid: liquid.into(),
        ullage: ullage.into(),
        geometry: TankGeometry::Sphere {},
        fill_limits: entry.fill_limits,
        interface: TankInterfaceTransfer {
            liquid_side: SurfaceHeatTransfer::Constant { h: entry.liquid_h },
            vapor_side: SurfaceHeatTransfer::Constant { h: entry.vapor_h },
            mass_transfer: None,
        },
        separation: TankSeparation::Instant,
        acceleration: Some(entry.acceleration),
        acceleration_schedule: None,
        wall_bands: Vec::new(),
        x: None,
        y: None,
    }
}

/// The constant coefficient of one side of the liquid surface; `None`
/// under the natural-convection law, which computes it.
pub fn side_h(side: &SurfaceHeatTransfer) -> Option<f64> {
    match side {
        SurfaceHeatTransfer::Constant { h } => Some(*h),
        SurfaceHeatTransfer::NaturalConvection {} => None,
    }
}

/// The volume of `tank` \[m³\] when both zone volumes are positive literals
/// (or formulas that resolve).
pub fn tank_volume(config: &NetworkConfig, tank: &Tank) -> Option<f64> {
    let volume = |id: &NodeId| {
        config
            .nodes
            .iter()
            .find(|n| &n.id == id)
            .and_then(|n| n.volume.as_ref())
            .and_then(|v| v.value())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    Some(volume(&tank.liquid)? + volume(&tank.ullage)?)
}

/// `geometry` changed to `shape`.  A diameter carries over between the
/// spheroid and the cylinder; a shape that needs one and had none starts
/// at the diameter of the sphere of the tank volume (`volume`), so the
/// switch is no change of size.  Without a volume the diameter is left at
/// 0 for validation to report.  A table starts empty: its rows come from
/// the user.
pub fn reshape(geometry: &TankGeometry, shape: TankShape, volume: Option<f64>) -> TankGeometry {
    if geometry.shape() == shape {
        return geometry.clone();
    }
    let carried = match geometry {
        TankGeometry::Spheroid { diameter } | TankGeometry::VerticalCylinder { diameter, .. } => {
            Some(*diameter)
        }
        _ => None,
    };
    let diameter = carried
        .or_else(|| volume.map(|v| openflume_core::math::cbrt(6.0 * v / std::f64::consts::PI)))
        .unwrap_or(0.0);
    match shape {
        TankShape::Sphere => TankGeometry::Sphere {},
        TankShape::Spheroid => TankGeometry::Spheroid { diameter },
        TankShape::VerticalCylinder => TankGeometry::VerticalCylinder {
            diameter,
            heads: CylinderHeads::Flat,
            head_height: None,
        },
        TankShape::Table => TankGeometry::Table { points: Vec::new() },
    }
}

/// The tank `node` is a zone of, and whether it is the liquid zone.
pub fn tank_of_node<'a>(config: &'a NetworkConfig, node: &str) -> Option<(&'a Tank, bool)> {
    config.tanks.iter().flatten().find_map(|t| {
        if t.liquid == node {
            Some((t, true))
        } else if t.ullage == node {
            Some((t, false))
        } else {
            None
        }
    })
}

/// Drop every tank whose liquid or ullage node is gone, every wall band
/// whose solid is gone, and clear a band conductor that is gone (the field
/// is required, so validation then asks for one).
pub fn prune_tanks(config: &mut NetworkConfig) {
    let fluid: HashSet<String> = config.nodes.iter().map(|n| n.id.to_string()).collect();
    let solids: HashSet<String> = config
        .solid_nodes
        .iter()
        .flatten()
        .map(|n| n.id.to_string())
        .collect();
    let conductors: HashSet<String> = config
        .conductors
        .iter()
        .flatten()
        .map(|c| c.id.to_string())
        .collect();
    let Some(tanks) = config.tanks.as_mut() else {
        return;
    };
    tanks.retain(|t| fluid.contains(t.liquid.as_str()) && fluid.contains(t.ullage.as_str()));
    for t in tanks.iter_mut() {
        t.wall_bands
            .retain(|b| b.solid.as_str().is_empty() || solids.contains(b.solid.as_str()));
        for b in &mut t.wall_bands {
            for c in [&mut b.liquid_conductor, &mut b.ullage_conductor] {
                if !c.as_str().is_empty() && !conductors.contains(c.as_str()) {
                    *c = ConductorId::from("");
                }
            }
        }
    }
    if tanks.is_empty() {
        config.tanks = None;
    }
}

/// How a copied tank is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyLabel {
    /// Duplicate: `<label> copy`.
    Copy,
    /// Paste: the label as it is.
    Keep,
}

/// Copies of the `source` tanks whose two zones were both copied
/// (`nodes`: original → copy), with fresh ids not in `taken`.  A wall band
/// comes along when its solid and both its conductors were copied too
/// (`conductors`: original → copy); otherwise it would tie the copy to the
/// original's wall.
pub fn copy_tanks(
    source: &[Tank],
    nodes: &HashMap<&str, &str>,
    conductors: &HashMap<&str, &str>,
    taken: &mut HashSet<TankId>,
    label: CopyLabel,
    offset: f64,
) -> Vec<Tank> {
    let mut out = Vec::new();
    for t in source {
        let (Some(liquid), Some(ullage)) =
            (nodes.get(t.liquid.as_str()), nodes.get(t.ullage.as_str()))
        else {
            continue;
        };
        let mut copy = t.clone();
        copy.id = create_id("tank", taken);
        taken.insert(copy.id.clone());
        if label == CopyLabel::Copy {
            copy.label = Some(format!(
                "{} copy",
                t.label
                    .as_deref()
                    .filter(|l| !l.is_empty())
                    .unwrap_or(t.id.as_str())
            ));
        }
        copy.liquid = (*liquid).into();
        copy.ullage = (*ullage).into();
        copy.wall_bands = t
            .wall_bands
            .iter()
            .filter_map(|b| {
                Some(WallBand {
                    solid: (*nodes.get(b.solid.as_str())?).into(),
                    liquid_conductor: (*conductors.get(b.liquid_conductor.as_str())?).into(),
                    ullage_conductor: (*conductors.get(b.ullage_conductor.as_str())?).into(),
                    ..b.clone()
                })
            })
            .collect();
        copy.x = copy.x.map(|x| x + offset);
        copy.y = copy.y.map(|y| y + offset);
        out.push(copy);
    }
    out
}

/// Which field of a wall band a canvas pick fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BandSlot {
    Solid,
    LiquidConductor,
    UllageConductor,
}

impl BandSlot {
    pub const ALL: [BandSlot; 3] = [
        BandSlot::Solid,
        BandSlot::LiquidConductor,
        BandSlot::UllageConductor,
    ];

    /// The persisted field name.
    pub const fn as_str(self) -> &'static str {
        match self {
            BandSlot::Solid => "solid",
            BandSlot::LiquidConductor => "liquidConductor",
            BandSlot::UllageConductor => "ullageConductor",
        }
    }

    /// The panel's label of the field.
    pub const fn label(self) -> &'static str {
        match self {
            BandSlot::Solid => "Wall solid",
            BandSlot::LiquidConductor => "Liquid conductor",
            BandSlot::UllageConductor => "Ullage conductor",
        }
    }
}

/// A wall-band field waiting for a click on the canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandPick {
    pub tank: TankId,
    pub band: usize,
    pub slot: BandSlot,
}

/// Why `candidate` cannot fill `slot` of a band of `tank` (`None` when it
/// can): a wall solid is a solid node; a band conductor is a convection
/// conductor between the band's solid (when set) and the zone it serves.
pub fn band_pick_error(
    config: &NetworkConfig,
    tank: &Tank,
    band: usize,
    slot: BandSlot,
    candidate: &str,
) -> Option<String> {
    match slot {
        BandSlot::Solid => match config
            .solid_nodes
            .iter()
            .flatten()
            .find(|s| s.id == candidate)
        {
            Some(s) if s.solid_type == SolidKind::Solid => None,
            Some(_) => Some(format!("{candidate} is an ambient: pick a solid node")),
            None => Some(PICK_A_SOLID.into()),
        },
        BandSlot::LiquidConductor | BandSlot::UllageConductor => {
            let Some(c) = config
                .conductors
                .iter()
                .flatten()
                .find(|c| c.id == candidate)
            else {
                return Some(PICK_A_CONDUCTOR.into());
            };
            if !matches!(c.spec, ConductorType::Convection { .. }) {
                return Some(format!("{candidate} is not a convection conductor"));
            }
            let zone = if slot == BandSlot::LiquidConductor {
                &tank.liquid
            } else {
                &tank.ullage
            };
            if &c.from != zone && &c.to != zone {
                return Some(format!("{candidate} does not connect to {zone}"));
            }
            let solid = tank
                .wall_bands
                .get(band)
                .map(|b| b.solid.as_str())
                .unwrap_or("");
            if !solid.is_empty() && c.from != solid && c.to != solid {
                return Some(format!("{candidate} does not connect to {solid}"));
            }
            None
        }
    }
}

/// The value at the scrubbed `time_index` (the last sample when `None`).
fn at(series: &[f64], time_index: Option<usize>) -> Option<f64> {
    let i = time_index.unwrap_or(series.len().saturating_sub(1));
    series.get(i.min(series.len().saturating_sub(1))).copied()
}

/// The liquid fill fraction and level \[m\] of tank `id` at `time_index`
/// of a transient run (tanks are transient only).
pub fn tank_level(result: &SolveOutput, id: &str, time_index: Option<usize>) -> Option<(f64, f64)> {
    let SolveOutput::Transient(t) = result else {
        return None;
    };
    let r = t.tanks.as_ref()?.get(id)?;
    let fill = at(&r.fill_fraction, time_index).filter(|v| v.is_finite())?;
    let level = at(&r.level, time_index).unwrap_or(f64::NAN);
    Some((fill, level))
}
