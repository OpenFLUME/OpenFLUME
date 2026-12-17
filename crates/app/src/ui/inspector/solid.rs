//! Solid / ambient node panel.

use egui::{Id, Ui};
use openflume_core::schema::{Param, SolidKind, SolidPropertySpec, SolveMode};
use openflume_core::solid_properties::SolidProperty;

use super::node::{group_select, position_fields, schedule};
use super::param_row;
use super::solid_property::solid_property_field;
use super::widgets::{self, labelled, section, select};
use crate::state::fields::FieldDef;
use crate::state::store::Store;
use crate::state::units::QuantityKind as Q;
use crate::ui::ctx::FieldCtx;

const TEMPERATURE: FieldDef = FieldDef::new("temperature", "Temperature", Q::Temperature, 1.0);
const MASS: FieldDef = FieldDef::new("mass", "Mass", Q::Dimensionless, 0.1)
    .optional()
    .with_note("kg");
const HEAT_INPUT: FieldDef = FieldDef::new("heatInput", "Heat input", Q::Power, 1.0).optional();

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(node) = ctx
        .config
        .solid_nodes
        .iter()
        .flatten()
        .find(|n| n.id == id)
        .cloned()
    else {
        ui.label("This solid node no longer exists.");
        return;
    };
    let salt = format!("solid-{id}");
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
            store.update_solid_node(id, |n| n.label = label);
        }
    });
    if let Some(kind) = select(
        ui,
        Id::unique((&salt, "type")),
        "Type",
        &node.solid_type,
        &[(SolidKind::Solid, "Solid"), (SolidKind::Ambient, "Ambient")],
    ) {
        store.update_solid_node(id, |n| n.solid_type = kind);
    }
    group_select(ui, store, ctx, &salt, node.group.as_deref(), |s, g| {
        s.update_solid_node(id, |n| n.group = g);
    });
    section(ui, "Position (m)");
    position_fields(ui, store, ctx, &salt, id, node.position.as_ref(), false);

    section(ui, "Thermal");
    if let Some(Some(v)) = param_row(
        ui,
        &salt,
        ctx,
        &TEMPERATURE,
        &format!("solid '{id}'.temperature"),
        Some(&node.temperature),
    ) {
        store.update_solid_node(id, |n| n.temperature = v);
    }
    if node.solid_type == SolidKind::Solid {
        if let Some(v) = param_row(
            ui,
            &salt,
            ctx,
            &MASS,
            &format!("solid '{id}'.mass"),
            node.mass.as_ref(),
        ) {
            store.update_solid_node(id, |n| n.mass = v);
        }
        let cp = node
            .cp
            .clone()
            .unwrap_or(SolidPropertySpec::Constant(500.0));
        let transient = ctx.config.settings.mode == SolveMode::Transient;
        if let Some(spec) = solid_property_field(
            ui,
            Id::unique((&salt, "cp")),
            ctx,
            "cp",
            SolidProperty::Cp,
            &cp,
            &format!("solid node '{id}'"),
            transient,
        ) {
            store.update_solid_node(id, |n| n.cp = Some(spec));
        }
    }
    if let Some(v) = param_row(
        ui,
        &salt,
        ctx,
        &HEAT_INPUT,
        &format!("solid '{id}'.heatInput"),
        node.heat_input.as_ref(),
    ) {
        store.update_solid_node(id, |n| n.heat_input = v);
    }
    if node.solid_type == SolidKind::Ambient {
        section(ui, "Temperature schedule");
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
                s.update_solid_node(id, |n| n.temperature_schedule = rows);
            },
        );
    }
    let _ = Param::Value(0.0);
}
