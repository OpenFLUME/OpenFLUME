//! The contextual property inspector (right dock): one panel per selection kind.
//!
//! Every edit goes through a store action, so an inspector gesture is one undo
//! step.  Field widgets live in [`widgets`]; the per-entity panels are plain
//! functions of `(ui, store, ctx)`.

mod branch;
mod conductor;
mod junction;
mod misc;
mod multi;
mod node;
mod results;
mod solid;
mod solid_property;
pub mod widgets;

use egui::{Id, RichText, Ui};
use openflume_core::schema::Param;

use crate::state::fields::FieldDef;
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;
use widgets::ParamChange;

pub fn heading_for(sel: &Selection) -> String {
    match sel {
        Selection::Node(_) => "Node".into(),
        Selection::SolidNode(_) => "Solid Node".into(),
        Selection::Branch(_) => "Branch".into(),
        Selection::Conductor(_) => "Conductor".into(),
        Selection::Group(_) => "Subnetwork".into(),
        Selection::Note(_) => "Note".into(),
        Selection::Multi(items) => format!("{} selected", items.len()),
        Selection::None => String::new(),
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
    widgets::param_field(ui, Id::new((salt, def.key)), ctx, def, path, value).map(change_to_option)
}

/// Show the inspector for the current selection.
pub fn show(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx) {
    let sel = store.selection().clone();
    ui.label(RichText::new(heading_for(&sel)).heading());
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            results::show(ui, store);
            show_selection(ui, store, ctx, &sel)
        });
    widgets::formula_browser(ui.ctx(), ctx);
}

fn show_selection(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, sel: &Selection) {
    match sel {
        Selection::None => {
            ui.label(
                RichText::new("Select a node, branch, or group to edit properties.")
                    .color(theme::TEXT_3),
            );
        }
        Selection::Node(id) => node::show(ui, store, ctx, id),
        Selection::SolidNode(id) => solid::show(ui, store, ctx, id),
        Selection::Branch(id) => branch::show(ui, store, ctx, id),
        Selection::Conductor(id) => conductor::show(ui, store, ctx, id),
        Selection::Group(id) => misc::group(ui, store, id),
        Selection::Note(id) => misc::note(ui, store, id),
        Selection::Multi(items) => multi::show(ui, store, ctx, items),
    }
}
