//! Two-zone tank panel: identity and the two zones, the geometry, the fill
//! limits, the heat- and mass-transfer laws of the liquid surface, separation, the
//! acceleration and its schedule, the wall bands (with a pick on the canvas
//! for their solid and conductors), and the model's validation messages for
//! the tank.
//!
//! Also the "Tank" section of a zone node's panel.

use egui::{Id, Ui};
use openflume_core::fluid_assignment::resolve_fluid_spec;
use openflume_core::param_bindings::resolve_network_parameters_typed;
use openflume_core::schema::{
    ConductorType, CylinderHeads, FluidModelKind, SolidKind, SurfaceHeatTransfer, SurfaceLaw,
    SurfaceMassTransfer, Tank, TankGeometry, TankSeparation, TankShape, WallCondensation,
};
use openflume_core::validate::issue::EntityKind;
use openflume_core::validate::tanks::validate_tanks;

use super::branch::endpoint_select;
use super::hx::PICK_ON_CANVAS;
use super::widgets::{
    self, GRID_CELL_WIDTH, NumberChange, display_text, hint, labelled, number_commit,
    parse_literal, section, select, unit_number,
};
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::state::tank_ui::{
    BandPick, BandSlot, heads_label, reshape, separation_label, shape_label, side_h, tank_of_node,
    tank_volume,
};
use crate::state::units::QuantityKind as Q;
use crate::ui::components::{self as c, ButtonKind, ControlSize};
use crate::ui::ctx::FieldCtx;
use crate::ui::icons::{Icon, icon_button_small, icon_text_button};

/// The display name of a surface heat-transfer law.
fn law_label(law: SurfaceLaw) -> &'static str {
    match law {
        SurfaceLaw::Constant => "Constant h",
        SurfaceLaw::NaturalConvection => "Natural convection",
    }
}

fn set_number(change: Option<NumberChange>) -> Option<Option<f64>> {
    change.map(|c| match c {
        NumberChange::Set(v) => Some(v),
        NumberChange::Clear => None,
    })
}

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(tank) = ctx
        .config
        .tanks
        .iter()
        .flatten()
        .find(|t| t.id == id)
        .cloned()
    else {
        ui.label("This tank no longer exists.");
        return;
    };
    let salt = format!("tank-{id}");

    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            tank.label.as_deref().unwrap_or(""),
            ui.available_width(),
            id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            store.update_tank(id, |t| t.label = label);
        }
    });
    if let Some(n) = endpoint_select(ui, ctx, &salt, "Liquid", tank.liquid.as_str()) {
        store.update_tank(id, |t| t.liquid = n.into());
    }
    if let Some(n) = endpoint_select(ui, ctx, &salt, "Ullage", tank.ullage.as_str()) {
        store.update_tank(id, |t| t.ullage = n.into());
    }
    ui.horizontal(|ui| {
        for (zone, name) in [(&tank.liquid, "liquid"), (&tank.ullage, "ullage")] {
            if ctx.config.nodes.iter().any(|n| &n.id == zone)
                && c::button(
                    ui,
                    ButtonKind::Ghost,
                    ControlSize::Xs,
                    None,
                    &format!("Go to {zone}"),
                )
                .on_hover_text(format!("Select the {name} node"))
                .clicked()
            {
                store.jump_to(Selection::Node(zone.clone()));
            }
        }
    });
    hint(
        ui,
        "The tank volume is the sum of the two node volumes; the initial fill is the \
         liquid node's share of it.",
    );

    geometry(ui, store, ctx, &salt, &tank);
    fill_limits(ui, store, ctx, &salt, &tank);
    surface(ui, store, ctx, &salt, &tank);
    acceleration(ui, store, ctx, &salt, &tank);
    wall_bands(ui, store, ctx, &salt, &tank);

    // The checks read node volumes and conductor coefficients, which may be
    // formulas: they run on the resolved numbers, as the solver would see
    // them.  A formula error is reported by the field it belongs to.
    if let Ok(resolved) = resolve_network_parameters_typed(ctx.config) {
        for issue in validate_tanks(&resolved.config) {
            if issue.subject() == Some((EntityKind::Tank, id)) {
                widgets::error_line(ui, &issue.to_string());
            }
        }
    }
}

fn geometry(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, tank: &Tank) {
    let id = tank.id.as_str();
    section(ui, "Geometry");
    let shapes: Vec<(TankShape, &str)> = TankShape::ALL
        .iter()
        .map(|s| (*s, shape_label(*s)))
        .collect();
    if let Some(shape) = select(
        ui,
        Id::unique((salt, "shape")),
        "Shape",
        &tank.geometry.shape(),
        &shapes,
    ) {
        let volume = tank_volume(ctx.config, tank);
        store.update_tank(id, |t| t.geometry = reshape(&t.geometry, shape, volume));
    }
    match &tank.geometry {
        TankGeometry::Sphere {} => {
            hint(ui, "A sphere of the tank volume.");
        }
        TankGeometry::Spheroid { diameter } => {
            if let Some(Some(d)) = set_number(unit_number(
                ui,
                Id::unique((salt, "diameter")),
                ctx,
                "Diameter",
                Q::Length,
                None,
                Some(*diameter),
                false,
            )) {
                store.update_tank(id, |t| {
                    if let TankGeometry::Spheroid { diameter } = &mut t.geometry {
                        *diameter = d;
                    }
                });
            }
            hint(
                ui,
                "Vertical axis of revolution; the height is the one that holds the tank volume.",
            );
        }
        TankGeometry::VerticalCylinder {
            diameter,
            heads,
            head_height,
        } => {
            if let Some(Some(d)) = set_number(unit_number(
                ui,
                Id::unique((salt, "diameter")),
                ctx,
                "Diameter",
                Q::Length,
                None,
                Some(*diameter),
                false,
            )) {
                store.update_tank(id, |t| {
                    if let TankGeometry::VerticalCylinder { diameter, .. } = &mut t.geometry {
                        *diameter = d;
                    }
                });
            }
            let options: Vec<(CylinderHeads, &str)> = CylinderHeads::ALL
                .iter()
                .map(|h| (*h, heads_label(*h)))
                .collect();
            if let Some(next) = select(ui, Id::unique((salt, "heads")), "Heads", heads, &options) {
                store.update_tank(id, |t| {
                    if let TankGeometry::VerticalCylinder {
                        heads, head_height, ..
                    } = &mut t.geometry
                    {
                        *heads = next;
                        if next == CylinderHeads::Flat {
                            *head_height = None;
                        }
                    }
                });
            }
            if *heads == CylinderHeads::Ellipsoidal
                && let Some(v) = set_number(unit_number(
                    ui,
                    Id::unique((salt, "headHeight")),
                    ctx,
                    "Head height",
                    Q::Length,
                    None,
                    *head_height,
                    true,
                ))
            {
                store.update_tank(id, |t| {
                    if let TankGeometry::VerticalCylinder { head_height, .. } = &mut t.geometry {
                        *head_height = v;
                    }
                });
            }
            hint(
                ui,
                "The straight section is as long as the tank volume needs. 2:1 heads have a \
                 head height of a quarter of the diameter.",
            );
        }
        TankGeometry::Table { points } => {
            if let Some(next) = table_editor(ui, Id::unique((salt, "table")), ctx, points) {
                store.update_tank(id, |t| t.geometry = TankGeometry::Table { points: next });
            }
            hint(
                ui,
                "Liquid surface area and level against the liquid volume fraction, from fill 0 \
                 to fill 1; linear in between.",
            );
        }
    }
}

/// The three-column `[fill, interfaceArea, level]` grid of a table tank.
fn table_editor(ui: &mut Ui, id: Id, ctx: &FieldCtx, rows: &[[f64; 3]]) -> Option<Vec<[f64; 3]>> {
    let kinds = [Q::Dimensionless, Q::Area, Q::Length];
    let units: Vec<String> = kinds
        .iter()
        .map(|k| ctx.prefs.get(*k).to_string())
        .collect();
    let mut working = rows.to_vec();
    let mut next = None;
    egui::Grid::new(id.with("grid"))
        .num_columns(4)
        .show(ui, |ui| {
            for (i, title) in ["Fill", "Area", "Level"].into_iter().enumerate() {
                let symbol = ctx.prefs.unit(kinds[i]).symbol;
                if kinds[i] == Q::Dimensionless {
                    ui.label(title);
                } else {
                    ui.label(format!("{title} ({symbol})"));
                }
            }
            ui.end_row();
            let mut remove = None;
            for (r, row) in rows.iter().enumerate() {
                for col in 0..3 {
                    let model = display_text(row[col], kinds[col], &units[col]);
                    if let Some(text) =
                        number_commit(ui, id.with(("cell", r, col)), &model, GRID_CELL_WIDTH)
                        && let Some(si) = parse_literal(&text, kinds[col], &units[col])
                    {
                        working[r][col] = si;
                        next = Some(working.clone());
                    }
                }
                if icon_button_small(ui, Icon::Delete, &format!("Remove row {}", r + 1)).clicked() {
                    remove = Some(r);
                }
                ui.end_row();
            }
            if let Some(r) = remove {
                working.remove(r);
                next = Some(working.clone());
            }
        });
    if icon_text_button(ui, Icon::Add, "Add row").clicked() {
        // A new row repeats the last one for the user to edit; the first
        // starts at fill 0.
        let row = working.last().copied().unwrap_or([0.0, 0.0, 0.0]);
        working.push(row);
        next = Some(working);
    }
    next
}

fn fill_limits(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, tank: &Tank) {
    let id = tank.id.as_str();
    section(ui, "Fill limits");
    for (i, (key, label)) in [("min", "Lower fill limit"), ("max", "Upper fill limit")]
        .into_iter()
        .enumerate()
    {
        if let Some(Some(v)) = set_number(unit_number(
            ui,
            Id::unique((salt, "fill", key)),
            ctx,
            label,
            Q::Dimensionless,
            None,
            Some(tank.fill_limits[i]),
            false,
        )) {
            store.update_tank(id, |t| t.fill_limits[i] = v);
        }
    }
    let initial = tank_volume(ctx.config, tank).and_then(|v| {
        let liquid = ctx
            .config
            .nodes
            .iter()
            .find(|n| n.id == tank.liquid)?
            .volume
            .as_ref()?
            .value()?;
        Some(liquid / v)
    });
    hint(
        ui,
        &match initial {
            Some(f) => format!(
                "Liquid volume fractions at which the surface reaches the tank's stops; they \
                 bracket the initial fill of {}.",
                crate::state::format::format_sig(f, 4)
            ),
            None => "Liquid volume fractions at which the surface reaches the tank's stops; \
                     they bracket the initial fill."
                .into(),
        },
    );
}

fn surface(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, tank: &Tank) {
    let id = tank.id.as_str();
    section(ui, "Liquid surface");
    let laws: Vec<(SurfaceLaw, &str)> = SurfaceLaw::ALL
        .iter()
        .map(|l| (*l, law_label(*l)))
        .collect();
    for (liquid, name, side) in [
        (true, "Liquid side", &tank.interface.liquid_side),
        (false, "Vapor side", &tank.interface.vapor_side),
    ] {
        if let Some(law) = select(
            ui,
            Id::unique((salt, name, "law")),
            &format!("{name} law"),
            &side.law(),
            &laws,
        ) && law != side.law()
        {
            store.update_tank(id, |t| {
                let s = if liquid {
                    &mut t.interface.liquid_side
                } else {
                    &mut t.interface.vapor_side
                };
                *s = match law {
                    SurfaceLaw::Constant => SurfaceHeatTransfer::Constant { h: 0.0 },
                    SurfaceLaw::NaturalConvection => SurfaceHeatTransfer::NaturalConvection {},
                };
            });
        }
        let Some(h) = side_h(side) else {
            continue;
        };
        if let Some(Some(h)) = set_number(unit_number(
            ui,
            Id::unique((salt, name, "h")),
            ctx,
            &format!("{name} h"),
            Q::HeatTransferCoeff,
            None,
            Some(h),
            false,
        )) {
            store.update_tank(id, |t| {
                let s = if liquid {
                    &mut t.interface.liquid_side
                } else {
                    &mut t.interface.vapor_side
                };
                *s = SurfaceHeatTransfer::Constant { h };
            });
        }
    }
    hint(
        ui,
        "The surface is at the saturation temperature of the vapor pressure over it: the \
         ullage pressure, or the vapor's partial pressure with a gas in the ullage. \
         Constant h starts at 0, no heat across the surface: enter the value for your case. \
         Natural convection computes h from the zone's properties at the film temperature \
         and the tank's acceleration, for a horizontal surface; it needs a sphere, spheroid \
         or cylinder.",
    );
    mass_transfer(ui, store, ctx, salt, tank);
    let separations: Vec<(TankSeparation, &str)> = TankSeparation::ALL
        .iter()
        .map(|s| (*s, separation_label(*s)))
        .collect();
    if let Some(s) = select(
        ui,
        Id::unique((salt, "separation")),
        "Separation",
        &tank.separation,
        &separations,
    ) {
        store.update_tank(id, |t| t.separation = s);
    }
}

/// The diffusion of the vapor through the gas of a `realMixture` ullage,
/// shown when the ullage is one or the tank has the fields.  Entering one
/// field before the other leaves the other at 0, which validation refuses
/// until it is set; clearing either removes both.
fn mass_transfer(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, tank: &Tank) {
    let id = tank.id.as_str();
    let mixture = ctx
        .config
        .nodes
        .iter()
        .find(|n| n.id == tank.ullage)
        .is_some_and(|n| resolve_fluid_spec(ctx.config, n).model == FluidModelKind::RealMixture);
    let mt = tank.interface.mass_transfer.as_ref();
    if !mixture && mt.is_none() {
        return;
    }
    for (diffusion, label, quantity, unit) in [
        (true, "ρD₁₂", Q::Dimensionless, Some("kg/(m·s)")),
        (false, "Film thickness", Q::Length, None),
    ] {
        let value = mt.map(|m| {
            if diffusion {
                m.rho_d12
            } else {
                m.film_thickness
            }
        });
        match set_number(unit_number(
            ui,
            Id::unique((salt, label)),
            ctx,
            label,
            quantity,
            unit,
            value,
            true,
        )) {
            Some(Some(v)) => {
                store.update_tank(id, |t| {
                    let m = t
                        .interface
                        .mass_transfer
                        .get_or_insert(SurfaceMassTransfer {
                            rho_d12: 0.0,
                            film_thickness: 0.0,
                        });
                    if diffusion {
                        m.rho_d12 = v;
                    } else {
                        m.film_thickness = v;
                    }
                });
            }
            Some(None) => {
                store.update_tank(id, |t| t.interface.mass_transfer = None);
            }
            None => {}
        }
    }
    hint(
        ui,
        "The vapor diffuses through a stagnant film of the ullage gas: the density times \
         the binary diffusion coefficient of the pair, ρD₁₂, at the tank's temperature, and \
         the film thickness. The evaporation rate scales with their ratio. Neither has a \
         default.",
    );
}

fn acceleration(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, tank: &Tank) {
    let id = tank.id.as_str();
    section(ui, "Acceleration");
    if let Some(v) = set_number(unit_number(
        ui,
        Id::unique((salt, "acceleration")),
        ctx,
        "Acceleration",
        Q::Dimensionless,
        Some("m/s²"),
        tank.acceleration,
        true,
    )) {
        store.update_tank(id, |t| t.acceleration = v);
    }
    hint(
        ui,
        "Along the tank axis, bottom to top; 9.80665 at standard gravity. It has no \
         default: set it or a schedule, which overrides it.",
    );
    labelled(ui, "Schedule", |_| {});
    let rows = tank.acceleration_schedule.as_deref().unwrap_or(&[]);
    if let Some(next) = widgets::schedule_editor(
        ui,
        Id::unique((salt, "accelerationSchedule")),
        ctx,
        rows,
        ("Time", Q::Time),
        ("Acceleration", Q::Dimensionless),
    ) {
        store.update_tank(id, |t| {
            t.acceleration_schedule = (!next.is_empty()).then_some(next);
        });
    }
}

/// The name of an element in a select: `id — label`.
fn named(id: &str, label: Option<&str>) -> String {
    label
        .filter(|l| !l.is_empty() && *l != id)
        .map(|l| format!("{id} — {l}"))
        .unwrap_or_else(|| id.to_string())
}

/// The choices of `slot` of a band: the solid nodes, or the convection
/// conductors that touch the zone; the current value is always listed.
fn slot_options(
    ctx: &FieldCtx,
    tank: &Tank,
    slot: BandSlot,
    current: &str,
) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> = vec![(
        String::new(),
        match slot {
            BandSlot::Solid => "Select a solid node".into(),
            _ => "Select a conductor".into(),
        },
    )];
    match slot {
        BandSlot::Solid => options.extend(
            ctx.config
                .solid_nodes
                .iter()
                .flatten()
                .filter(|s| s.solid_type == SolidKind::Solid)
                .map(|s| (s.id.to_string(), named(s.id.as_str(), s.label.as_deref()))),
        ),
        BandSlot::LiquidConductor | BandSlot::UllageConductor => {
            let zone = if slot == BandSlot::LiquidConductor {
                &tank.liquid
            } else {
                &tank.ullage
            };
            options.extend(
                ctx.config
                    .conductors
                    .iter()
                    .flatten()
                    .filter(|k| {
                        matches!(k.spec, ConductorType::Convection { .. })
                            && (&k.from == zone || &k.to == zone)
                    })
                    .map(|k| (k.id.to_string(), named(k.id.as_str(), k.label.as_deref()))),
            );
        }
    }
    if !current.is_empty() && !options.iter().any(|(v, _)| v == current) {
        options.push((current.to_string(), current.to_string()));
    }
    options
}

fn wall_bands(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, salt: &str, tank: &Tank) {
    let id = tank.id.as_str();
    section(ui, "Wall bands");
    hint(
        ui,
        "A band ties a wall solid to the liquid and to the ullage through two convection \
         conductors. The tank scales their areas by the band's wetted fraction.",
    );
    let mut remove = None;
    for (i, band) in tank.wall_bands.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("Band {}", i + 1));
            if icon_button_small(ui, Icon::Delete, &format!("Remove wall band {}", i + 1)).clicked()
            {
                remove = Some(i);
            }
        });
        for slot in BandSlot::ALL {
            let current = match slot {
                BandSlot::Solid => band.solid.as_str(),
                BandSlot::LiquidConductor => band.liquid_conductor.as_str(),
                BandSlot::UllageConductor => band.ullage_conductor.as_str(),
            };
            let options = slot_options(ctx, tank, slot, current);
            let refs: Vec<(String, &str)> = options
                .iter()
                .map(|(v, l)| (v.clone(), l.as_str()))
                .collect();
            if let Some(next) = select(
                ui,
                Id::unique((salt, "band", i, slot.as_str())),
                slot.label(),
                &current.to_string(),
                &refs,
            ) && !next.is_empty()
                && let Err(e) = store.set_tank_band_field(id, i, slot, &next)
            {
                store.set_notice(e);
            }
            let pick = BandPick {
                tank: tank.id.clone(),
                band: i,
                slot,
            };
            let waiting = store.view.tank_pick.as_ref() == Some(&pick);
            ui.horizontal(|ui| {
                if waiting {
                    hint(
                        ui,
                        match slot {
                            BandSlot::Solid => "Click the wall's solid node on the canvas",
                            _ => "Click the conductor on the canvas",
                        },
                    );
                    if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, "Cancel").clicked() {
                        store.set_tank_pick(None);
                    }
                } else if c::button(
                    ui,
                    ButtonKind::Ghost,
                    ControlSize::Xs,
                    Some(Icon::Crosshair),
                    PICK_ON_CANVAS,
                )
                .on_hover_text(format!("Click the band's {} on the canvas", slot.as_str()))
                .clicked()
                {
                    store.set_tank_pick(Some(pick));
                }
            });
        }
        for (k, label) in [(0, "Bottom height"), (1, "Top height")] {
            if let Some(Some(z)) = set_number(unit_number(
                ui,
                Id::unique((salt, "band", i, "z", k)),
                ctx,
                label,
                Q::Length,
                None,
                Some(band.z[k]),
                false,
            )) {
                store.update_tank(id, |t| {
                    if let Some(b) = t.wall_bands.get_mut(i) {
                        b.z[k] = z;
                    }
                });
            }
        }
        if let Some(v) = set_number(unit_number(
            ui,
            Id::unique((salt, "band", i, "condensation")),
            ctx,
            "Film condensation h",
            Q::HeatTransferCoeff,
            None,
            band.condensation.as_ref().map(|c| c.h),
            true,
        )) {
            store.update_tank(id, |t| {
                if let Some(b) = t.wall_bands.get_mut(i) {
                    b.condensation = v.map(|h| WallCondensation { h });
                }
            });
        }
    }
    if let Some(i) = remove {
        store.update_tank(id, |t| {
            if i < t.wall_bands.len() {
                t.wall_bands.remove(i);
            }
        });
        if store.view.tank_pick.as_ref().is_some_and(|p| p.tank == id) {
            store.set_tank_pick(None);
        }
    }
    if icon_text_button(ui, Icon::Add, "Add wall band").clicked() {
        store.add_tank_band(id);
    }
    if !tank.wall_bands.is_empty() {
        hint(
            ui,
            "Heights are above the tank bottom. Blank film condensation h leaves the dry wall \
             without condensation.",
        );
    }
}

/// The "Tank" section of a fluid node that is a tank zone: which tank and
/// zone, and a jump to the tank.
pub fn zone_section(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, node: &str) {
    let Some((tank, liquid)) = tank_of_node(ctx.config, node) else {
        return;
    };
    section(ui, "Tank");
    let name = tank
        .label
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or(tank.id.as_str())
        .to_string();
    let tid = tank.id.clone();
    labelled(
        ui,
        if liquid {
            "Liquid zone of"
        } else {
            "Ullage of"
        },
        |ui| {
            if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, &name)
                .on_hover_text("Select the tank")
                .clicked()
            {
                store.jump_to(Selection::Tank(tid));
            }
        },
    );
    hint(
        ui,
        "The tank sets this node's volume as the liquid level moves; the two zones share one \
         pressure.",
    );
}
