//! Subnetwork and note panels.

use egui::{Id, RichText, Ui};

use super::widgets::{self, labelled, section};
use crate::state::store::Store;
use crate::ui::components::ButtonKind;
use crate::ui::icons::{Icon, icon_text_button, icon_text_button_kind};
use crate::ui::theme;
use crate::ui::tokens::space;

pub fn group(ui: &mut Ui, store: &mut Store, id: &str) {
    let Some(g) = store
        .config()
        .groups
        .iter()
        .flatten()
        .find(|g| g.id == id)
        .cloned()
    else {
        ui.label("This subnetwork no longer exists.");
        return;
    };
    let members = store
        .config()
        .nodes
        .iter()
        .filter(|n| n.group.as_deref() == Some(id))
        .count()
        + store
            .config()
            .solid_nodes
            .iter()
            .flatten()
            .filter(|n| n.group.as_deref() == Some(id))
            .count();
    section(ui, "Identity");
    labelled(ui, "Label", |ui| {
        if let Some(text) = widgets::text_commit(
            ui,
            Id::unique(("group-label", id)),
            &g.label,
            ui.available_width(),
            id,
        ) {
            store.update_group(id, |g| g.label = text);
        }
    });
    ui.label(
        RichText::new(format!(
            "{members} member{}",
            if members == 1 { "" } else { "s" }
        ))
        .color(theme::TEXT_2),
    );
    ui.label(
        RichText::new(format!("Canvas position ({}, {})", g.x, g.y))
            .small()
            .color(theme::TEXT_3),
    );
    ui.add_space(space::S03);
    ui.horizontal(|ui| {
        if icon_text_button(ui, Icon::OpenTab, "Open tab")
            .on_hover_text("Open the subnetwork in its own tab (or double-click it)")
            .clicked()
        {
            store.open_group_tab(id);
        }
        if icon_text_button(ui, Icon::Close, "Ungroup")
            .on_hover_text("Members return to the main canvas; groups never affect results")
            .clicked()
        {
            store.remove_group(id);
        }
    });
}

pub fn note(ui: &mut Ui, store: &mut Store, id: &str) {
    let Some(n) = store
        .config()
        .notes
        .iter()
        .flatten()
        .find(|n| n.id == id)
        .cloned()
    else {
        ui.label("This note no longer exists.");
        return;
    };
    section(ui, "Note");
    labelled(ui, "Text", |ui| {
        if let Some(text) =
            widgets::multiline_commit(ui, Id::unique(("note-text-inspector", id)), &n.text, 5)
        {
            store.update_note(id, |n| n.text = text);
        }
    });
    for (label, key, value) in [
        ("X", "x", Some(n.x)),
        ("Y", "y", Some(n.y)),
        ("Width", "w", n.width),
        ("Height", "h", n.height),
    ] {
        let fit = matches!(key, "w" | "h");
        if let Some(v) = widgets::plain_number(
            ui,
            Id::unique(("note", id, key)),
            label,
            value,
            if fit { "fit to text" } else { "" },
        ) {
            match key {
                "x" => {
                    if let Some(x) = v {
                        store.update_note(id, |n| n.x = x);
                    }
                }
                "y" => {
                    if let Some(y) = v {
                        store.update_note(id, |n| n.y = y);
                    }
                }
                "w" => {
                    store.update_note(id, |n| {
                        n.width = v.map(|w| w.max(crate::state::canvas_geometry::NOTE_MIN_WIDTH))
                    });
                }
                _ => {
                    store.update_note(id, |n| {
                        n.height = v.map(|h| h.max(crate::state::canvas_geometry::NOTE_MIN_HEIGHT))
                    });
                }
            }
        }
    }
    widgets::hint(
        ui,
        "Clear Width or Height to return to fit-to-text. Notes never stale results.",
    );
    ui.add_space(space::S03);
    if icon_text_button_kind(ui, ButtonKind::DangerGhost, Icon::Delete, "Delete note").clicked() {
        store.remove_note(id);
    }
}
