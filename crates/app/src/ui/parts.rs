//! The Parts panel (a tab of the left dock): a searchable, grouped list of
//! everything that can be added to the canvas.  A node-like part is dragged
//! onto the canvas, or clicked and then placed with a click on the canvas; a
//! flow or thermal part is dragged onto a connection to retype it, or clicked
//! to arm it for click-click connecting.  The catalogue is
//! [`crate::state::parts`]; arming and placing go through the canvas state.

use egui::{Align2, Id, Rect, Role, Sense, Ui, WidgetInfo, vec2};

use super::canvas::{CanvasRequest, CanvasState};
use super::components as c;
use super::icons::{Icon, icon_button_small};
use super::theme;
use crate::state::entity_summary::GlyphSpec;
use crate::state::parts::{Part, PartGroup, PartKind, PlaceKind, filter_parts, parts_catalog};
use crate::state::store::Store;
use crate::ui::tokens::{color, font, radius, size, space, stroke};

/// The search field's widget id (focused by `/`).
pub const SEARCH_ID: &str = "parts-search";

fn armed(store: &Store, st: &CanvasState, part: &Part) -> bool {
    match &part.kind {
        PartKind::Place(k) => st.place_armed == Some(*k),
        PartKind::Branch(t) => store.view.branch_tool.as_deref() == Some(t.as_str()),
        PartKind::Conductor(k) => store.view.conductor_tool.as_deref() == Some(k.as_str()),
        PartKind::Interface(k) => store.view.interface_tool == Some(*k),
        PartKind::Shaft => store.view.shaft_tool,
    }
}

fn paint_icon(painter: &egui::Painter, rect: Rect, kind: &PartKind) {
    let glyph = match kind {
        PartKind::Place(PlaceKind::Boundary) => GlyphSpec::Node { boundary: true },
        PartKind::Place(PlaceKind::Internal) => GlyphSpec::Node { boundary: false },
        PartKind::Place(PlaceKind::Solid) => GlyphSpec::SolidNode { ambient: false },
        PartKind::Place(PlaceKind::Ambient) => GlyphSpec::SolidNode { ambient: true },
        PartKind::Place(PlaceKind::Note) => GlyphSpec::Note,
        PartKind::Place(PlaceKind::Tank) => GlyphSpec::Tank,
        PartKind::Conductor(k) => GlyphSpec::Conductor {
            kind: k.as_str().to_string(),
        },
        PartKind::Interface(k) => GlyphSpec::Interface {
            kind: k.as_str().to_string(),
        },
        PartKind::Shaft => GlyphSpec::Shaft,
        PartKind::Branch(tool) => {
            let component = if tool.starts_with("userComponent:") {
                "userComponent"
            } else {
                tool.as_str()
            };
            super::canvas::paint_flow_icon(painter, rect, component);
            return;
        }
    };
    super::canvas_glyph::paint(painter, rect, &glyph);
}

/// One part row (a list row, `CONTROL_XS`): the part's glyph, its label, its
/// hint as the row's detail, the shortcut badge on the right.  Hover and the
/// armed (selected) state are the list's.  Returns the response (click and
/// drag sensing).
fn part_row(ui: &mut Ui, part: &Part, selected: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(
        vec2(ui.available_width(), size::CONTROL_XS),
        Sense::click_and_drag(),
    );
    let tip = match (&part.kind, part.shortcut) {
        (PartKind::Place(_), Some(k)) => format!(
            "{}: drag onto the canvas, or click then click on the canvas ({k})",
            part.label
        ),
        (PartKind::Place(_), None) => format!(
            "{}: drag onto the canvas, or click then click on the canvas",
            part.label
        ),
        (PartKind::Shaft, _) => format!(
            "{}: click with pumps, turbines or compressors selected to link them, or click \
             to arm and then click each machine",
            part.label
        ),
        (_, Some(k)) => format!(
            "{}: click to arm, then click two nodes; drag onto a connection to retype it ({k})",
            part.label
        ),
        (_, None) => format!(
            "{}: click to arm, then click two nodes; drag onto a connection to retype it",
            part.label
        ),
    };
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &part.label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        let fill = if selected {
            color::HIGHLIGHT
        } else if r.hovered() {
            color::LAYER_HOVER_01
        } else {
            color::TRANSPARENT
        };
        painter.rect_filled(rect, radius::CONTROL, fill);
        let icon = Rect::from_center_size(
            rect.left_center() + vec2(space::S02 + size::ICON / 2.0, 0.0),
            vec2(size::ICON, size::ICON),
        );
        paint_icon(&painter, icon, &part.kind);
        let text_x = icon.right() + space::S03;
        let badge_w = if part.shortcut.is_some() {
            size::ICON + space::S03
        } else {
            0.0
        };
        let right = rect.right() - badge_w - space::S02;
        let one_line = |text: &str, style: &font::TypeStyle, width: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.to_string(),
                style.font_id(),
                color::UNSET,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
            painter.layout_job(job)
        };
        let (text, detail) = if selected {
            (color::TEXT_PRIMARY, color::TEXT_SECONDARY)
        } else {
            (color::TEXT_SECONDARY, color::TEXT_HELPER)
        };
        let galley = one_line(&part.label, &font::BODY, right - text_x);
        let label_w = galley.size().x;
        painter.galley(
            egui::pos2(text_x, rect.center().y - galley.size().y / 2.0),
            galley,
            text,
        );
        if !part.hint.is_empty() {
            let x = text_x + label_w + space::S03;
            let g = one_line(&part.hint, &font::LABEL, right - x);
            painter.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, detail);
        }
        if let Some(k) = part.shortcut {
            let b = Rect::from_center_size(
                egui::pos2(
                    rect.right() - space::S02 - size::ICON / 2.0,
                    rect.center().y,
                ),
                vec2(size::ICON, size::ICON),
            );
            painter.rect_stroke(
                b,
                radius::CONTROL,
                stroke::border(color::BORDER_SUBTLE_01),
                egui::StrokeKind::Inside,
            );
            painter.text(
                b.center(),
                Align2::CENTER_CENTER,
                k,
                font::LABEL.font_id(),
                color::TEXT_SECONDARY,
            );
        }
    }
    r.on_hover_text(tip)
}

/// Use a part: click arms it (a second click releases).
fn arm(store: &mut Store, st: &mut CanvasState, part: &Part, already: bool) {
    match &part.kind {
        PartKind::Place(k) => {
            st.place_armed = if already { None } else { Some(*k) };
            store.set_branch_tool(None);
            store.set_conductor_tool(None);
        }
        PartKind::Branch(t) => {
            st.place_armed = None;
            store.set_conductor_tool(None);
            store.set_branch_tool(if already { None } else { Some(t.clone()) });
        }
        PartKind::Conductor(k) => {
            st.place_armed = None;
            store.set_branch_tool(None);
            store.set_conductor_tool(if already {
                None
            } else {
                Some(k.as_str().to_string())
            });
        }
        PartKind::Interface(k) => {
            st.place_armed = None;
            store.set_interface_tool(if already { None } else { Some(*k) });
        }
        PartKind::Shaft => {
            st.place_armed = None;
            let picked = store.selected_free_machines();
            if already {
                store.set_shaft_tool(false);
            } else if picked.is_empty() {
                store.set_shaft_tool(true);
            } else if let Err(e) = store.create_shaft(&picked) {
                st.connect_error = Some(e);
            }
        }
    }
}

/// Draw the panel.  Requests for the shell (component dialogs) are appended
/// to `requests`.
pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    requests: &mut Vec<CanvasRequest>,
) {
    let search = c::Field::bare()
        .id(Id::unique(SEARCH_ID))
        .placeholder(&Icon::Search.with("Search parts (/)"))
        .show(ui, &mut st.parts.query);
    search
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search parts (/)"));
    if std::mem::take(&mut st.parts.focus_search) {
        search.request_focus();
    }
    if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.parts.query.clear();
        search.surrender_focus();
    }
    ui.add_space(space::S02);
    let catalog = parts_catalog(&store.library().components);
    let query = st.parts.query.trim().to_string();
    let matches = filter_parts(&catalog, &query);
    egui::ScrollArea::vertical()
        .id_salt("parts-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if matches.is_empty() {
                c::list_hint(ui, 0, &format!("No part matches \"{query}\""));
            }
            for group in PartGroup::ALL {
                let in_group: Vec<&Part> = matches
                    .iter()
                    .copied()
                    .filter(|p| p.group == group)
                    .collect();
                let library = group == PartGroup::Library;
                if in_group.is_empty() && !(library && query.is_empty()) {
                    continue;
                }
                ui.add_space(space::S03);
                c::row(ui, size::CONTROL_XS, |ui| {
                    ui.add_space(space::S02);
                    ui.label(theme::text(
                        &font::HEADING_01,
                        group.label(),
                        color::TEXT_PRIMARY,
                    ));
                    if library {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button_small(ui, Icon::Package, "Component library…").clicked()
                            {
                                requests.push(CanvasRequest::LibraryWindow);
                            }
                            if icon_button_small(ui, Icon::Refresh, "Refresh local components")
                                .clicked()
                            {
                                requests.push(CanvasRequest::RefreshLibrary);
                            }
                            if icon_button_small(ui, Icon::Add, "New component…").clicked() {
                                requests.push(CanvasRequest::NewComponent(None));
                            }
                        });
                    }
                });
                let expanded = !query.is_empty() || st.parts.expanded.contains(&group);
                let hidden = in_group.iter().filter(|p| p.secondary).count();
                for part in &in_group {
                    if part.secondary && !expanded {
                        continue;
                    }
                    let on = armed(store, st, part);
                    let r = part_row(ui, part, on);
                    if r.drag_started() {
                        st.placing = Some(part.kind.clone());
                    }
                    if r.clicked() {
                        arm(store, st, part, on);
                    }
                }
                if hidden > 0 && query.is_empty() {
                    let text = if expanded {
                        "Show fewer".to_string()
                    } else {
                        format!("+ {hidden} more")
                    };
                    if c::button(ui, c::ButtonKind::Ghost, c::ControlSize::Xs, None, &text)
                        .on_hover_text(format!("Advanced parts of {}", group.label()))
                        .clicked()
                    {
                        if expanded {
                            st.parts.expanded.remove(&group);
                        } else {
                            st.parts.expanded.insert(group);
                        }
                    }
                }
                if library && in_group.is_empty() && query.is_empty() {
                    c::list_hint(ui, 0, "No local components yet: New… creates one.");
                }
            }
            ui.add_space(space::S03);
            ui.label(theme::text(
                &font::HELPER,
                "Drag from a node's port into empty space to add a pipe and a node.",
                color::TEXT_HELPER,
            ));
        });
}
