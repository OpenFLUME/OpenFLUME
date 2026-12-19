//! The two passes of a heat exchanger (manual §4.3.20) in the property
//! panel: the exchanger's **Other stream** row (chooser, pick on the canvas,
//! a jump to the other pass) and the **Heat exchanger** section of the
//! branch it names.  Both show the validation messages about the pairing.

use egui::{Id, Ui};

use super::widgets::{self, hint, labelled, section, select};
use crate::state::hx_ui::{eligible_partners, exchanger_messages, exchanger_of, partner_of};
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::ui::components::{self as c, ButtonKind, ControlSize};
use crate::ui::ctx::FieldCtx;
use crate::ui::icons::Icon;

/// The label of the exchanger's pick-on-canvas button.
pub const PICK_ON_CANVAS: &str = "Pick on canvas";

fn name(ctx: &FieldCtx, id: &str) -> String {
    ctx.config
        .branches
        .iter()
        .find(|b| b.id == id)
        .and_then(|b| b.label.as_deref())
        .filter(|l| !l.is_empty() && *l != id)
        .map(|l| format!("{id} — {l}"))
        .unwrap_or_else(|| id.to_string())
}

/// The exchanger's **Other stream** row and its messages.
pub fn other_stream(
    ui: &mut Ui,
    store: &mut Store,
    ctx: &FieldCtx,
    id: &str,
    salt: &str,
    other: &str,
) {
    let mut options: Vec<(String, String)> = vec![(String::new(), "Select a branch".into())];
    let current = (!other.is_empty()).then_some(other);
    options.extend(
        eligible_partners(ctx.config, id)
            .into_iter()
            .map(|b| b.as_str())
            .chain(current.filter(|o| {
                !eligible_partners(ctx.config, id)
                    .iter()
                    .any(|b| b.as_str() == *o)
            }))
            .map(|b| (b.to_string(), name(ctx, b))),
    );
    let refs: Vec<(String, &str)> = options
        .iter()
        .map(|(v, l)| (v.clone(), l.as_str()))
        .collect();
    if let Some(next) = select(
        ui,
        Id::unique((salt, "hx-other")),
        "Other stream",
        &other.to_string(),
        &refs,
    ) && !next.is_empty()
        && let Err(e) = store.set_hx_partner(id, &next)
    {
        store.set_notice(e);
    }
    let waiting = store.view.hx_pick.as_deref() == Some(id);
    ui.horizontal(|ui| {
        if waiting {
            hint(ui, "Click the other stream's branch on the canvas");
            if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, "Cancel").clicked() {
                store.set_hx_pick(None);
            }
        } else if c::button(
            ui,
            ButtonKind::Ghost,
            ControlSize::Xs,
            Some(Icon::Crosshair),
            PICK_ON_CANVAS,
        )
        .on_hover_text("Click the branch that carries the other stream")
        .clicked()
        {
            store.set_hx_pick(Some(id.to_string()));
        }
        if let Some(o) = partner_of(ctx.config, id)
            && ctx.config.branches.iter().any(|b| b.id == o)
            && c::button(
                ui,
                ButtonKind::Ghost,
                ControlSize::Xs,
                None,
                &format!("Go to {o}"),
            )
            .on_hover_text("Select the other stream's branch")
            .clicked()
        {
            store.jump_to(Selection::Branch(o.into()));
        }
    });
    for message in exchanger_messages(ctx.config, id, false) {
        widgets::error_line(ui, &message);
    }
}

/// The **Heat exchanger** section of a branch that is an exchanger's other
/// pass: which exchanger, a jump to it, and the pairing's messages.
pub fn partner_section(ui: &mut Ui, store: &mut Store, ctx: &FieldCtx, id: &str) {
    let Some(hx) = exchanger_of(ctx.config, id) else {
        return;
    };
    section(ui, "Heat exchanger");
    labelled(ui, "Other stream of", |ui| {
        if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, &name(ctx, hx))
            .on_hover_text("Select the heat exchanger")
            .clicked()
        {
            store.jump_to(Selection::Branch(hx.into()));
        }
    });
    hint(
        ui,
        "This branch is the second pass of the exchanger: its own component sets the \
         pressure drop, and the exchanger's UA and arrangement set the duty.",
    );
    for message in exchanger_messages(ctx.config, hx, true) {
        widgets::error_line(ui, &message);
    }
}
