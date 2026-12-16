//! The Parts panel (a tab of the left dock): a searchable, grouped list of
//! everything that can be added to the canvas.  A node-like part is dragged
//! onto the canvas, or clicked and then placed with a click on the canvas; a
//! flow or thermal part is dragged onto a connection to retype it, or clicked
//! to arm it for click-click connecting.  The catalogue is
//! [`crate::state::parts`]; arming and placing go through the canvas state.

use egui::{Align2, FontId, Id, Rect, RichText, Sense, Ui, WidgetInfo, WidgetType, vec2};

use super::canvas::{CanvasRequest, CanvasState};
use super::icons::{Icon, icon_button_small};
use super::theme;
use crate::state::entity_summary::GlyphSpec;
use crate::state::parts::{Part, PartGroup, PartKind, PlaceKind, filter_parts, parts_catalog};
use crate::state::store::Store;

/// The search field's widget id (focused by `/`).
pub const SEARCH_ID: &str = "parts-search";

fn armed(store: &Store, st: &CanvasState, part: &Part) -> bool {
    match &part.kind {
        PartKind::Place(k) => st.place_armed == Some(*k),
        PartKind::Branch(t) => store.view.branch_tool.as_deref() == Some(t.as_str()),
        PartKind::Conductor(k) => store.view.conductor_tool.as_deref() == Some(k.as_str()),
    }
}

fn paint_icon(painter: &egui::Painter, rect: Rect, kind: &PartKind) {
    let glyph = match kind {
        PartKind::Place(PlaceKind::Boundary) => GlyphSpec::Node { boundary: true },
        PartKind::Place(PlaceKind::Internal) => GlyphSpec::Node { boundary: false },
        PartKind::Place(PlaceKind::Solid) => GlyphSpec::SolidNode { ambient: false },
        PartKind::Place(PlaceKind::Ambient) => GlyphSpec::SolidNode { ambient: true },
        PartKind::Place(PlaceKind::Note) => GlyphSpec::Note,
        PartKind::Conductor(k) => GlyphSpec::Conductor {
            kind: k.as_str().to_string(),
        },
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

/// One part row: icon, label (and hint), shortcut badge.  Returns the
/// response (click and drag sensing).
fn part_row(ui: &mut Ui, part: &Part, selected: bool) -> egui::Response {
    let h = if part.hint.is_empty() { 26.0 } else { 34.0 };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
    let tip = match (&part.kind, part.shortcut) {
        (PartKind::Place(_), Some(k)) => format!(
            "{}: drag onto the canvas, or click then click on the canvas ({k})",
            part.label
        ),
        (PartKind::Place(_), None) => format!(
            "{}: drag onto the canvas, or click then click on the canvas",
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
    r.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, &part.label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        let fill = if selected {
            theme::with_alpha(theme::ACCENT, 90)
        } else if r.hovered() {
            theme::BG_3
        } else {
            theme::BG_2
        };
        painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 4.0, fill);
        if selected {
            painter.rect_stroke(
                rect.shrink2(vec2(0.0, 1.0)),
                4.0,
                theme::stroke(1.0, theme::LINE_FOCUS),
                egui::StrokeKind::Inside,
            );
        }
        let icon = Rect::from_center_size(rect.left_center() + vec2(16.0, 0.0), vec2(20.0, 20.0));
        paint_icon(&painter, icon, &part.kind);
        let text_x = rect.left() + 34.0;
        let badge_w = if part.shortcut.is_some() { 22.0 } else { 0.0 };
        let max_text = (rect.right() - badge_w - 6.0 - text_x).max(10.0);
        let label_pos = if part.hint.is_empty() {
            egui::pos2(text_x, rect.center().y)
        } else {
            egui::pos2(text_x, rect.top() + 11.0)
        };
        let one_line = |text: &str, size: f32, color| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.to_string(),
                FontId::proportional(size),
                color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(max_text);
            painter.layout_job(job)
        };
        let galley = one_line(&part.label, 12.5, theme::TEXT_1);
        painter.galley(
            label_pos - vec2(0.0, galley.size().y / 2.0),
            galley,
            theme::TEXT_1,
        );
        if !part.hint.is_empty() {
            let g = one_line(&part.hint, 10.5, theme::TEXT_3);
            painter.galley(
                egui::pos2(text_x, rect.bottom() - 10.0 - g.size().y / 2.0),
                g,
                theme::TEXT_3,
            );
        }
        if let Some(k) = part.shortcut {
            let b = Rect::from_center_size(
                egui::pos2(rect.right() - 14.0, rect.center().y),
                vec2(16.0, 16.0),
            );
            painter.rect_stroke(
                b,
                3.0,
                theme::stroke(1.0, theme::LINE_2),
                egui::StrokeKind::Inside,
            );
            painter.text(
                b.center(),
                Align2::CENTER_CENTER,
                k,
                FontId::monospace(10.0),
                theme::TEXT_2,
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
    let search = ui.add(
        egui::TextEdit::singleline(&mut st.parts.query)
            .id(Id::new(SEARCH_ID))
            .hint_text("Search parts (/)")
            .desired_width(f32::INFINITY),
    );
    search.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Search parts (/)")
    });
    if std::mem::take(&mut st.parts.focus_search) {
        search.request_focus();
    }
    if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.parts.query.clear();
        search.surrender_focus();
    }
    ui.add_space(theme::SPACE_SM);
    let catalog = parts_catalog(&store.library().components);
    let query = st.parts.query.trim().to_string();
    let matches = filter_parts(&catalog, &query);
    egui::ScrollArea::vertical()
        .id_salt("parts-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if matches.is_empty() {
                ui.label(
                    RichText::new(format!("No part matches \"{query}\""))
                        .small()
                        .color(theme::TEXT_3),
                );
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
                ui.add_space(theme::SPACE_SM);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(group.label().to_uppercase())
                            .size(9.5)
                            .color(theme::TEXT_3),
                    );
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
                    if ui
                        .link(RichText::new(text).size(11.5))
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
                    ui.label(
                        RichText::new("No local components yet: New… creates one.")
                            .small()
                            .color(theme::TEXT_3),
                    );
                }
            }
            ui.add_space(theme::SPACE_MD);
            ui.label(
                RichText::new("Drag from a node's port into empty space to add a pipe and a node.")
                    .small()
                    .color(theme::TEXT_3),
            );
        });
}
