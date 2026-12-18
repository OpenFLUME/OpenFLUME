//! Interface panel: identity, the two chambers, the type and the force-law
//! fields the type accepts, with the model's validation messages for it.

use egui::{Id, Ui};
use openflume_core::param_bindings::resolve_network_parameters_typed;
use openflume_core::schema::InterfaceKind;
use openflume_core::validate::interfaces::validate_interfaces;
use openflume_core::validate::issue::EntityKind;
use serde_json::json;

use super::branch::endpoint_select;
use super::widgets::{self, NumberChange, labelled, section, select, unit_number};
use crate::state::component_registry::interface_label;
use crate::state::fields::{get_number, interface_fields, set_field};
use crate::state::store::Store;
use crate::ui::ctx::FieldCtx;

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(itf) = ctx
        .config
        .interfaces
        .iter()
        .flatten()
        .find(|i| i.id == id)
        .cloned()
    else {
        ui.label("This interface no longer exists.");
        return;
    };
    let salt = format!("interface-{id}");

    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique((&salt, "label")),
            itf.label.as_deref().unwrap_or(""),
            ui.available_width(),
            id,
        ) {
            let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
            store.update_interface(id, |i| i.label = label);
        }
    });
    if let Some(from) = endpoint_select(ui, ctx, &salt, "From", itf.from.as_str()) {
        store.update_interface(id, |i| i.from = from.into());
    }
    if let Some(to) = endpoint_select(ui, ctx, &salt, "To", itf.to.as_str()) {
        store.update_interface(id, |i| i.to = to.into());
    }
    widgets::hint(
        ui,
        "Positive displacement moves the boundary into To: From grows by area × x.",
    );
    let kinds: Vec<(InterfaceKind, &str)> = InterfaceKind::ALL
        .iter()
        .map(|k| (*k, interface_label(*k)))
        .collect();
    if let Some(kind) = select(ui, Id::unique((&salt, "type")), "Type", &itf.kind, &kinds) {
        store.set_interface_type(id, kind);
    }

    section(ui, "Parameters");
    for def in interface_fields(itf.kind) {
        if let Some(change) = unit_number(
            ui,
            Id::unique((&salt, def.key)),
            ctx,
            def.label,
            def.quantity,
            def.unit_note,
            get_number(&itf, def.key),
            def.optional,
        ) {
            let value = match change {
                NumberChange::Set(v) => Some(json!(v)),
                NumberChange::Clear => None,
            };
            store.update_interface(id, |i| {
                let _ = set_field(i, def.key, value);
            });
        }
    }
    // The checks read node volumes, which may be formulas: they run on the
    // resolved numbers, as the solver would see them.  A formula error is
    // reported by the field it belongs to.
    if let Ok(resolved) = resolve_network_parameters_typed(ctx.config) {
        for issue in validate_interfaces(&resolved.config) {
            if issue.subject() == Some((EntityKind::Interface, id)) {
                widgets::error_line(ui, &issue.to_string());
            }
        }
    }
}
