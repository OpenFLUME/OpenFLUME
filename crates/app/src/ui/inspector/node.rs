//! Fluid node panel.

use egui::{Id, RichText, Ui};
use openflume_core::schema::{
    ConductorType, FluidModelKind, GasCushion, NodeKind, Param, PhysicalPosition,
};

use super::widgets::{self, ParamChange, labelled, section, select};
use super::{change_to_option, param_row};
use crate::state::fields::FieldDef;
use crate::state::fluids_ui::fluid_spec_label;
use crate::state::store::Store;
use crate::state::units::QuantityKind as Q;
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;

const PRESSURE: FieldDef = FieldDef::new("pressure", "Pressure", Q::Pressure, 1e3);
const TEMPERATURE: FieldDef = FieldDef::new("temperature", "Temperature", Q::Temperature, 1.0);
const VOLUME: FieldDef = FieldDef::new("volume", "Volume", Q::Volume, 1e-3);
const HEAT_INPUT: FieldDef = FieldDef::new("heatInput", "Heat input", Q::Power, 1.0);
const GAS_VOLUME: FieldDef =
    FieldDef::new("initialGasVolume", "Initial gas volume", Q::Volume, 1e-3);
const POLYTROPIC: FieldDef = FieldDef::new(
    "polytropicIndex",
    "Polytropic index (1.0–1.4)",
    Q::Dimensionless,
    0.01,
);
const POS_X: FieldDef = FieldDef::new("x", "X", Q::Length, 0.1).optional();
const POS_Y: FieldDef = FieldDef::new("y", "Y", Q::Length, 0.1).optional();
const POS_Z: FieldDef = FieldDef::new("z", "Z", Q::Length, 0.1).optional();

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(node) = ctx.config.nodes.iter().find(|n| n.id == id).cloned() else {
        ui.label("This node no longer exists.");
        return;
    };
    let salt = format!("node-{id}");
    let boundary = node.node_type == NodeKind::Boundary;

    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            node.label.as_deref().unwrap_or(""),
            ui.available_width(),
            id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            store.update_node(id, |n| n.label = label);
        }
    });
    if let Some(kind) = select(
        ui,
        Id::unique((&salt, "type")),
        "Type",
        &node.node_type,
        &[
            (NodeKind::Internal, "Internal"),
            (NodeKind::Boundary, "Boundary"),
        ],
    ) {
        store.update_node(id, |n| n.node_type = kind);
    }
    group_select(ui, store, ctx, &salt, node.group.as_deref(), |store, g| {
        store.update_node(id, |n| n.group = g);
    });
    if let Some(names) = ctx.config.fluids.as_ref().filter(|f| !f.is_empty()) {
        let mut options: Vec<(Option<String>, String)> = vec![(
            None,
            format!("Default ({})", fluid_spec_label(&ctx.config.fluid)),
        )];
        options.extend(names.keys().map(|k| (Some(k.clone()), k.clone())));
        let refs: Vec<(Option<String>, &str)> = options
            .iter()
            .map(|(v, l)| (v.clone(), l.as_str()))
            .collect();
        if let Some(choice) = select(
            ui,
            Id::unique((&salt, "fluid")),
            "Fluid",
            &node.fluid,
            &refs,
        ) {
            store.update_node(id, |n| n.fluid = choice);
        }
    }

    super::tank::zone_section(ui, store, ctx, id);

    section(ui, "Position (m)");
    position_fields(ui, store, ctx, &salt, id, node.position.as_ref(), true);

    section(ui, "Conditions");
    let real_fluid = {
        let spec = node
            .fluid
            .as_ref()
            .and_then(|f| ctx.config.fluids.as_ref()?.get(f))
            .unwrap_or(&ctx.config.fluid);
        spec.model == FluidModelKind::RealFluid
    };
    if let Some(v) = param_row(
        ui,
        &salt,
        ctx,
        &PRESSURE,
        &format!("node '{id}'.pressure"),
        node.pressure.as_ref(),
    ) {
        store.update_node(id, |n| n.pressure = v);
    }
    if real_fluid {
        let use_quality = node.quality.is_some();
        if let Some(choice) = select(
            ui,
            Id::unique((&salt, "statevar")),
            "State variable",
            &use_quality,
            &[(false, "Temperature"), (true, "Vapor quality")],
        ) {
            // The two are mutually exclusive: choosing one clears the other.
            store.update_node(id, |n| {
                if choice {
                    n.temperature = None;
                    n.quality = Some(n.quality.unwrap_or(0.0));
                } else {
                    n.quality = None;
                    n.temperature = Some(n.temperature.take().unwrap_or(Param::Value(293.0)));
                }
            });
        }
        if use_quality {
            if let Some(q) = widgets::plain_number(
                ui,
                Id::unique((&salt, "quality")),
                "Vapor quality",
                node.quality,
                "0–1",
            ) {
                store.update_node(id, |n| n.quality = q);
            }
        } else if let Some(v) = param_row(
            ui,
            &salt,
            ctx,
            &TEMPERATURE,
            &format!("node '{id}'.temperature"),
            node.temperature.as_ref(),
        ) {
            store.update_node(id, |n| n.temperature = v);
        }
    } else if let Some(v) = param_row(
        ui,
        &salt,
        ctx,
        &TEMPERATURE,
        &format!("node '{id}'.temperature"),
        node.temperature.as_ref(),
    ) {
        store.update_node(id, |n| n.temperature = v);
    }
    if !boundary
        && let Some(v) = param_row(
            ui,
            &salt,
            ctx,
            &VOLUME,
            &format!("node '{id}'.volume"),
            node.volume.as_ref(),
        )
    {
        store.update_node(id, |n| n.volume = v);
    }
    if let Some(v) = param_row(
        ui,
        &salt,
        ctx,
        &HEAT_INPUT,
        &format!("node '{id}'.heatInput"),
        node.heat_input.as_ref(),
    ) {
        store.update_node(id, |n| n.heat_input = v);
    }

    if boundary {
        section(ui, "Schedules");
        ui.label(
            RichText::new("Pressure schedule")
                .small()
                .color(theme::TEXT_2),
        );
        schedule(
            ui,
            store,
            ctx,
            &salt,
            "pschedule",
            node.pressure_schedule.as_deref(),
            ("Time", Q::Time),
            ("Pressure", Q::Pressure),
            |s, rows| {
                s.update_node(id, |n| n.pressure_schedule = rows);
            },
        );
        ui.label(
            RichText::new("Temperature schedule")
                .small()
                .color(theme::TEXT_2),
        );
        schedule(
            ui,
            store,
            ctx,
            &salt,
            "tschedule",
            node.temperature_schedule.as_deref(),
            ("Time", Q::Time),
            ("Temperature", Q::Temperature),
            |s, rows| {
                s.update_node(id, |n| n.temperature_schedule = rows);
            },
        );
        // The cryogenic-front inlet value is only meaningful when some ttWf
        // conductor opts into the fluid-front model.
        let front_enabled = ctx.config.conductors.iter().flatten().any(|c| {
            matches!(&c.spec, ConductorType::Convection { correlation: Some(corr), .. } if corr.fluid_front == Some(true))
        });
        if front_enabled
            && let Some(v) = widgets::plain_number(
                ui,
                Id::unique((&salt, "front")),
                "Cryogenic front inlet",
                node.fluid_front_inlet,
                "0–1",
            )
        {
            store.update_node(id, |n| n.fluid_front_inlet = v);
        }
    } else {
        section(ui, "Trapped gas cushion");
        let cushion = node.gas_cushion.clone();
        let mut enabled = cushion.is_some();
        if crate::ui::components::checkbox(ui, &mut enabled, "Entrapped gas").changed() {
            store.update_node(id, |n| {
                n.gas_cushion = enabled.then_some(GasCushion {
                    initial_gas_volume: Param::Value(1e-4),
                    polytropic_index: Param::Value(1.4),
                });
            });
        }
        if let Some(c) = cushion {
            if let Some(v) = param_row(
                ui,
                &salt,
                ctx,
                &GAS_VOLUME,
                &format!("node '{id}'.gasCushion.initialGasVolume"),
                Some(&c.initial_gas_volume),
            ) && let Some(v) = v
            {
                store.update_node(id, |n| {
                    if let Some(g) = n.gas_cushion.as_mut() {
                        g.initial_gas_volume = v;
                    }
                });
            }
            if let Some(v) = param_row(
                ui,
                &salt,
                ctx,
                &POLYTROPIC,
                &format!("node '{id}'.gasCushion.polytropicIndex"),
                Some(&c.polytropic_index),
            ) && let Some(v) = v
            {
                store.update_node(id, |n| {
                    if let Some(g) = n.gas_cushion.as_mut() {
                        g.polytropic_index = v;
                    }
                });
            }
        }
    }

    // The composition names: the ideal-gas species, or the components of the
    // node's realMixture fluid.
    let composition: Option<Vec<String>> =
        openflume_core::fluid_assignment::resolved_fluid_name(&node)
            .and_then(|f| openflume_core::fluid_assignment::mixture_components(ctx.config, f))
            .map(<[String]>::to_vec)
            .or_else(|| {
                ctx.config
                    .species
                    .as_ref()
                    .filter(|s| !s.names.is_empty())
                    .map(|s| s.names.clone())
            });
    if let Some(names) = composition.filter(|n| !n.is_empty()) {
        section(ui, "Composition");
        let fractions = node.mass_fractions.clone().unwrap_or_default();
        for name in &names {
            let cur = fractions.get(name).copied();
            if let Some(v) = widgets::plain_number(
                ui,
                Id::unique((&salt, "mf", name)),
                name,
                cur,
                "mass fraction",
            ) {
                let name = name.clone();
                store.update_node(id, |n| {
                    let map = n.mass_fractions.get_or_insert_with(Default::default);
                    match v {
                        Some(x) => {
                            map.insert(name, x);
                        }
                        None => {
                            map.shift_remove(&name);
                        }
                    }
                    if map.is_empty() {
                        n.mass_fractions = None;
                    }
                });
            }
        }
        let sum: f64 = names.iter().filter_map(|n| fractions.get(n)).sum();
        ui.horizontal(|ui| {
            let ok = (sum - 1.0).abs() < 1e-9;
            ui.label(RichText::new(format!("Σ = {sum:.6}")).small().color(if ok {
                theme::OK
            } else {
                theme::WARN
            }));
            if ui.small_button("Normalize to 1").clicked() && sum > 0.0 {
                store.update_node(id, |n| {
                    if let Some(map) = n.mass_fractions.as_mut() {
                        for v in map.values_mut() {
                            *v /= sum;
                        }
                    }
                });
            }
        });
    }

    let touches_capillary = ctx.config.branches.iter().any(|b| {
        (b.from == id || b.to == id)
            && matches!(
                b.component,
                openflume_core::schema::BranchComponent::CapillaryChannel { .. }
            )
    });
    if touches_capillary
        && let Some(choice) = select(
            ui,
            Id::unique((&salt, "wet")),
            "Initially",
            &node.initially_wet,
            &[
                (None, "Default"),
                (Some(true), "Wet (liquid present)"),
                (Some(false), "Dry (gas)"),
            ],
        )
    {
        store.update_node(id, |n| n.initially_wet = choice);
    }

    // The reacting-junction (combustor) toggle is offered on internal nodes; a
    // junction on any other node (an invalid file) can still be removed.
    let has_junction = ctx.config.junctions.iter().flatten().any(|j| j.node == id);
    if node.node_type == NodeKind::Internal || has_junction {
        super::junction::editor(ui, store, ctx, &node);
    }
    super::junction::results(ui, store, ctx, id);
}

/// Subnetwork membership select shared by fluid and solid nodes.
pub(super) fn group_select(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    salt: &str,
    current: Option<&str>,
    apply: impl FnOnce(&mut Store, Option<String>),
) {
    let Some(groups) = ctx.config.groups.as_ref().filter(|g| !g.is_empty()) else {
        return;
    };
    let mut options: Vec<(Option<String>, String)> = vec![(None, "None".to_string())];
    options.extend(groups.iter().map(|g| {
        (
            Some(g.id.clone()),
            if g.label.is_empty() {
                g.id.clone()
            } else {
                g.label.clone()
            },
        )
    }));
    let refs: Vec<(Option<String>, &str)> = options
        .iter()
        .map(|(v, l)| (v.clone(), l.as_str()))
        .collect();
    let cur = current.map(str::to_string);
    if let Some(choice) = select(ui, Id::unique((salt, "group")), "Subnetwork", &cur, &refs) {
        apply(store, choice);
    }
}

/// The physical-position fields (x, y, z in metres, each optional).
pub(super) fn position_fields(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    salt: &str,
    id: &str,
    pos: Option<&PhysicalPosition>,
    is_fluid: bool,
) {
    for (def, get) in [
        (&POS_X, pos.and_then(|p| p.x.clone())),
        (&POS_Y, pos.and_then(|p| p.y.clone())),
        (&POS_Z, pos.and_then(|p| p.z.clone())),
    ] {
        let path = format!(
            "{} '{id}'.position.{}",
            if is_fluid { "node" } else { "solid" },
            def.key
        );
        if let Some(change) = widgets::param_field(
            ui,
            Id::unique((salt, "pos", def.key)),
            ctx,
            def,
            &path,
            get.as_ref(),
        ) {
            let v = change_to_option(change);
            let key = def.key;
            let apply = move |p: &mut Option<PhysicalPosition>| {
                let pos = p.get_or_insert_with(Default::default);
                match key {
                    "x" => pos.x = v.clone(),
                    "y" => pos.y = v.clone(),
                    _ => pos.z = v.clone(),
                }
                if pos.is_empty() {
                    *p = None;
                }
            };
            if is_fluid {
                store.update_node(id, |n| apply(&mut n.position));
            } else {
                store.update_solid_node(id, |n| apply(&mut n.position));
            }
        }
    }
}

/// A schedule grid bound to an `Option<Vec<[f64;2]>>` field.
pub(super) fn schedule(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    salt: &str,
    key: &str,
    rows: Option<&[[f64; 2]]>,
    left: (&str, Q),
    right: (&str, Q),
    apply: impl FnOnce(&mut Store, Option<Vec<[f64; 2]>>),
) {
    let current = rows.unwrap_or(&[]);
    if let Some(next) =
        widgets::schedule_editor(ui, Id::unique((salt, key)), ctx, current, left, right)
    {
        apply(store, (!next.is_empty()).then_some(next));
    }
    let _ = ParamChange::Clear;
}
