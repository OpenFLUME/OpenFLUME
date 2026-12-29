//! The contextual property inspector (right dock): one panel per selection kind.
//!
//! Every edit goes through a store action, so an inspector gesture is one undo
//! step.  Field widgets live in [`widgets`]; the per-entity panels are plain
//! functions of `(ui, store, ctx)`.

mod branch;
mod conductor;
mod hx;
mod interface;
mod junction;
mod misc;
mod multi;
mod node;
mod results;
mod shaft;
mod solid;
mod solid_property;
mod tank;
pub mod widgets;

use egui::{Id, Ui};
use openflume_core::schema::Param;

use crate::state::fields::FieldDef;
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::ui::components as c;
use crate::ui::ctx::FieldCtx;
use crate::ui::tokens::space;
use widgets::ParamChange;

pub fn heading_for(sel: &Selection) -> String {
    match sel {
        Selection::Node(_) => "Node".into(),
        Selection::SolidNode(_) => "Solid node".into(),
        Selection::Branch(_) => "Branch".into(),
        Selection::Conductor(_) => "Conductor".into(),
        Selection::Interface(_) => "Interface".into(),
        Selection::Shaft(_) => "Shaft".into(),
        Selection::Tank(_) => "Tank".into(),
        Selection::Group(_) => "Subnetwork".into(),
        Selection::Note(_) => "Note".into(),
        Selection::Multi(items) => format!("{} selected", items.len()),
        Selection::None => String::new(),
    }
}

/// The selected element's label (or id), for the inspector's title.
fn title_label(store: &Store, sel: &Selection) -> Option<String> {
    let c = store.config();
    let pick = |label: &Option<String>, id: &str| {
        label
            .clone()
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| id.to_string())
    };
    match sel {
        Selection::Node(id) => c
            .nodes
            .iter()
            .find(|n| &n.id == id)
            .map(|n| pick(&n.label, id.as_str())),
        Selection::Branch(id) => c
            .branches
            .iter()
            .find(|b| &b.id == id)
            .map(|b| pick(&b.label, id.as_str())),
        Selection::SolidNode(id) => c
            .solid_nodes
            .iter()
            .flatten()
            .find(|n| &n.id == id)
            .map(|n| pick(&n.label, id.as_str())),
        Selection::Conductor(id) => c
            .conductors
            .iter()
            .flatten()
            .find(|k| &k.id == id)
            .map(|k| pick(&k.label, id.as_str())),
        Selection::Interface(id) => c
            .interfaces
            .iter()
            .flatten()
            .find(|i| &i.id == id)
            .map(|i| pick(&i.label, id.as_str())),
        Selection::Shaft(id) => c
            .shafts
            .iter()
            .flatten()
            .find(|s| &s.id == id)
            .map(|s| pick(&s.label, id)),
        Selection::Tank(id) => c
            .tanks
            .iter()
            .flatten()
            .find(|t| &t.id == id)
            .map(|t| pick(&t.label, id.as_str())),
        Selection::Group(id) => c
            .groups
            .iter()
            .flatten()
            .find(|g| &g.id == id)
            .map(|g| g.label.clone()),
        Selection::Note(_) | Selection::Multi(_) | Selection::None => None,
    }
}

/// Convert a widget change into the stored option.
pub fn change_to_option(change: ParamChange) -> Option<Param> {
    match change {
        ParamChange::Set(p) => Some(p),
        ParamChange::Clear => None,
    }
}

/// One formula-capable field bound to an `Option<Param>` accessor.
pub(crate) fn param_row(
    ui: &mut Ui,
    salt: &str,
    ctx: &FieldCtx,
    def: &FieldDef,
    path: &str,
    value: Option<&Param>,
) -> Option<Option<Param>> {
    widgets::param_field(ui, Id::unique((salt, def.key)), ctx, def, path, value)
        .map(change_to_option)
}

/// Show the inspector for the current selection.  `inventory` is the channel
/// inventory of the current config and its result, if there is one.
pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    inventory: Option<&[crate::state::channels::ChannelDescriptor]>,
) {
    let sel = store.selection().clone();
    // The tool-window header: what is selected, and its name.
    let title = match title_label(store, &sel) {
        Some(name) => format!("{} · {name}", heading_for(&sel)),
        None => heading_for(&sel),
    };
    c::tool_window_header(ui, &title, |_| {});
    if let Some(path) = store.view.field_focus_request.take() {
        ui.data_mut(|d| d.insert_temp(egui::Id::unique(widgets::FOCUS_FIELD_KEY), path));
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::S02;
            results::show(ui, store, inventory);
            show_selection(ui, store, ctx, &sel)
        });
    widgets::formula_browser(ui.ctx(), ctx);
}

fn show_selection(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, sel: &Selection) {
    match sel {
        Selection::None => {
            c::empty_state(
                ui,
                crate::ui::icons::Icon::Crosshair,
                "Nothing selected",
                "Select a node, branch, or group to edit properties.",
                None,
            );
        }
        Selection::Node(id) => node::show(ui, store, ctx, id.as_str()),
        Selection::SolidNode(id) => solid::show(ui, store, ctx, id.as_str()),
        Selection::Branch(id) => branch::show(ui, store, ctx, id.as_str()),
        Selection::Conductor(id) => conductor::show(ui, store, ctx, id.as_str()),
        Selection::Interface(id) => interface::show(ui, store, ctx, id.as_str()),
        Selection::Shaft(id) => shaft::show(ui, store, ctx, id),
        Selection::Tank(id) => tank::show(ui, store, ctx, id.as_str()),
        Selection::Group(id) => misc::group(ui, store, id),
        Selection::Note(id) => misc::note(ui, store, id),
        Selection::Multi(items) => multi::show(ui, store, ctx, items),
    }
}
