//! Multi-selection panel: bulk-edit the numeric fields the selected elements
//! share, as ONE undo step.  Differing values read "Mixed".  Labels, endpoints,
//! schedules, gas cushions, property specs, convection models and physical
//! positions are excluded (they are per-element by nature).

use egui::{Id, RichText, Ui};
use openflume_core::schema::Param;
use serde_json::Value;

use super::widgets::{self, ParamChange, section};
use crate::state::fields::{
    FieldDef, FieldKind, branch_fields, conductor_fields, get_param, param_to_json, set_field,
};
use crate::state::selection::MultiItem;
use crate::state::store::Store;
use crate::state::units::QuantityKind as Q;
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;

const NODE_FIELDS: [FieldDef; 4] = [
    FieldDef::new("pressure", "Pressure", Q::Pressure, 1e3).optional(),
    FieldDef::new("temperature", "Temperature", Q::Temperature, 1.0).optional(),
    FieldDef::new("volume", "Volume", Q::Volume, 1e-3).optional(),
    FieldDef::new("heatInput", "Heat input", Q::Power, 1.0).optional(),
];
const SOLID_FIELDS: [FieldDef; 3] = [
    FieldDef::new("temperature", "Temperature", Q::Temperature, 1.0),
    FieldDef::new("mass", "Mass", Q::Dimensionless, 0.1)
        .optional()
        .with_note("kg"),
    FieldDef::new("heatInput", "Heat input", Q::Power, 1.0).optional(),
];

/// The shared value of a field across entities: the value, `Mixed`, or absent.
enum Shared {
    Same(Option<Param>),
    Mixed,
}

fn shared(values: impl Iterator<Item = Option<Param>>) -> Shared {
    let mut it = values;
    let Some(first) = it.next() else {
        return Shared::Same(None);
    };
    if it.all(|v| v == first) {
        Shared::Same(first)
    } else {
        Shared::Mixed
    }
}

#[allow(clippy::too_many_arguments)]
fn bulk_field(
    ui: &mut Ui,
    ctx: &FieldCtx,
    salt: &str,
    def: &FieldDef,
    values: Shared,
) -> Option<Option<Param>> {
    match values {
        Shared::Same(v) => widgets::param_field(
            ui,
            Id::unique((salt, def.key)),
            ctx,
            def,
            &format!("multi.{}", def.key),
            v.as_ref(),
        )
        .map(|c| match c {
            ParamChange::Set(p) => Some(p),
            ParamChange::Clear => None,
        }),
        Shared::Mixed => {
            // "Mixed": typing a value overwrites every member.
            let mixed = FieldDef::new(def.key, def.label, def.quantity, def.step).optional();
            let mut out = None;
            widgets::labelled(ui, def.label, |ui| {
                ui.label(RichText::new("Mixed").italics().color(theme::TEXT_3));
                if let Some(t) = widgets::text_commit(
                    ui,
                    Id::unique((salt, def.key, "mixed")),
                    "",
                    ui.available_width(),
                    "set all…",
                ) && let widgets::NumberChange::Set(v) = parse_for(&t, &mixed, ctx)
                {
                    out = Some(Some(Param::Value(v)));
                }
            });
            out
        }
    }
}

fn parse_for(text: &str, def: &FieldDef, ctx: &FieldCtx) -> widgets::NumberChange {
    let unit = ctx.prefs.get(def.quantity);
    match text.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => {
            widgets::NumberChange::Set(crate::state::units::convert_to_si(def.quantity, v, unit))
        }
        _ => widgets::NumberChange::Clear,
    }
}

pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, items: &[MultiItem]) {
    let cfg = ctx.config;
    let node_ids: Vec<&str> = items
        .iter()
        .filter_map(|i| {
            if let MultiItem::Node(id) = i {
                Some(id.as_str())
            } else {
                None
            }
        })
        .collect();
    let solid_ids: Vec<&str> = items
        .iter()
        .filter_map(|i| {
            if let MultiItem::SolidNode(id) = i {
                Some(id.as_str())
            } else {
                None
            }
        })
        .collect();
    let branch_ids: Vec<&str> = items
        .iter()
        .filter_map(|i| {
            if let MultiItem::Branch(id) = i {
                Some(id.as_str())
            } else {
                None
            }
        })
        .collect();
    let conductor_ids: Vec<&str> = items
        .iter()
        .filter_map(|i| {
            if let MultiItem::Conductor(id) = i {
                Some(id.as_str())
            } else {
                None
            }
        })
        .collect();
    let nodes: Vec<_> = cfg
        .nodes
        .iter()
        .filter(|n| node_ids.contains(&n.id.as_str()))
        .collect();
    let solids: Vec<_> = cfg
        .solid_nodes
        .iter()
        .flatten()
        .filter(|n| solid_ids.contains(&n.id.as_str()))
        .collect();
    let branches: Vec<_> = cfg
        .branches
        .iter()
        .filter(|b| branch_ids.contains(&b.id.as_str()))
        .collect();
    let conductors: Vec<_> = cfg
        .conductors
        .iter()
        .flatten()
        .filter(|c| conductor_ids.contains(&c.id.as_str()))
        .collect();

    let interfaces = items
        .iter()
        .filter(|i| matches!(i, MultiItem::Interface(_)))
        .count();
    let mut counts = format!(
        "{} fluid node(s), {} solid node(s), {} branch(es), {} conductor(s)",
        nodes.len(),
        solids.len(),
        branches.len(),
        conductors.len()
    );
    if interfaces > 0 {
        counts.push_str(&format!(", {interfaces} interface(s)"));
    }
    ui.label(RichText::new(counts).color(theme::TEXT_2));
    if interfaces > 0 {
        widgets::hint(ui, "Select one interface at a time to edit its fields.");
    }
    widgets::hint(
        ui,
        "Edits apply to every selected element as one undo step.",
    );
    let machines = store.selected_free_machines();
    if !machines.is_empty() {
        let names: Vec<&str> = machines.iter().map(|b| b.as_str()).collect();
        if crate::ui::components::button(
            ui,
            crate::ui::components::ButtonKind::Ghost,
            crate::ui::components::ControlSize::Xs,
            Some(crate::ui::icons::Icon::Link),
            crate::ui::canvas::LINK_ON_SHAFT,
        )
        .on_hover_text(format!("Put {} on one new shaft", names.join(", ")))
        .clicked()
            && let Err(e) = store.create_shaft(&machines)
        {
            store.set_notice(e);
        }
    }

    if !nodes.is_empty() {
        section(ui, "Fluid nodes");
        for def in &NODE_FIELDS {
            let vals = shared(nodes.iter().map(|n| get_param(*n, def.key)));
            if let Some(v) = bulk_field(ui, ctx, "multi-node", def, vals) {
                let ids: Vec<String> = nodes.iter().map(|n| n.id.to_string()).collect();
                store.edit(|c| {
                    for n in c
                        .nodes
                        .iter_mut()
                        .filter(|n| ids.iter().any(|v| *v == n.id))
                    {
                        let _ = set_field(n, def.key, v.as_ref().map(param_to_json));
                    }
                });
            }
        }
    }
    if !solids.is_empty() {
        section(ui, "Solid nodes");
        for def in &SOLID_FIELDS {
            let vals = shared(solids.iter().map(|n| get_param(*n, def.key)));
            if let Some(v) = bulk_field(ui, ctx, "multi-solid", def, vals) {
                if v.is_none() && !def.optional {
                    continue;
                }
                let ids: Vec<String> = solids.iter().map(|n| n.id.to_string()).collect();
                store.edit(|c| {
                    for n in c
                        .solid_nodes
                        .iter_mut()
                        .flatten()
                        .filter(|n| ids.iter().any(|v| *v == n.id))
                    {
                        let _ = set_field(n, def.key, v.as_ref().map(param_to_json));
                    }
                });
            }
        }
    }
    // Branches share fields only when they share a component type.
    let types: std::collections::BTreeSet<&str> =
        branches.iter().map(|b| b.component.type_name()).collect();
    if types.len() == 1 {
        let ty = *types.iter().next().expect("one type");
        section(ui, &format!("Branches ({ty})"));
        for def in branch_fields(ty)
            .iter()
            .filter(|d| d.kind == FieldKind::Param)
        {
            let vals = shared(branches.iter().map(|b| get_param(&b.component, def.key)));
            if let Some(v) = bulk_field(ui, ctx, "multi-branch", def, vals) {
                if v.is_none() && !def.optional {
                    continue;
                }
                let ids: Vec<String> = branches.iter().map(|b| b.id.to_string()).collect();
                store.edit(|c| {
                    for b in c
                        .branches
                        .iter_mut()
                        .filter(|b| ids.iter().any(|v| *v == b.id))
                    {
                        let _ = set_field(&mut b.component, def.key, v.as_ref().map(param_to_json));
                    }
                });
            }
        }
    } else if branches.len() > 1 {
        section(ui, "Branches");
        widgets::hint(
            ui,
            "Selected branches use different component types; select one type to bulk-edit its parameters.",
        );
    }
    let kinds: std::collections::BTreeSet<&str> =
        conductors.iter().map(|c| c.spec.kind()).collect();
    if kinds.len() == 1 {
        let kind = *kinds.iter().next().expect("one kind");
        section(ui, &format!("Conductors ({kind})"));
        for def in conductor_fields(kind) {
            let vals = shared(conductors.iter().map(|c| get_param(&c.spec, def.key)));
            if let Some(v) = bulk_field(ui, ctx, "multi-conductor", def, vals) {
                if v.is_none() && !def.optional {
                    continue;
                }
                let ids: Vec<String> = conductors.iter().map(|c| c.id.to_string()).collect();
                store.edit(|c| {
                    for k in c
                        .conductors
                        .iter_mut()
                        .flatten()
                        .filter(|k| ids.iter().any(|v| *v == k.id))
                    {
                        let _ = set_field(&mut k.spec, def.key, v.as_ref().map(param_to_json));
                    }
                });
            }
        }
    }
    let _: Option<Value> = None;
}
