//! The 3D (physical-position) view: placements for the scene and the
//! orientation chrome (axis triad, camera presets, readout).
//!
//! The 3D view is the SAME graph re-placed by physical position: every element
//! keeps its id, so selection, the inspector, hover and the connection tools
//! work untouched.  Only positions, stacking order and the depth fade are
//! derived here (see [`crate::state::physical_layout`]).  The layout spans the
//! whole model rather than the active tab, so a subnetwork tab stays anchored
//! where it physically sits relative to the rest of the plant.

use std::collections::HashMap;

use egui::{Align2, Area, Color32, Id, Order, Pos2, Rect, RichText, Ui, vec2};
use openflume_core::schema::NetworkConfig;

use crate::state::ground_grid::{GroundFrame, ground_frame};
use crate::state::physical_layout::{
    FluidElement, PositionedElement, physical_layout, project_layout,
};
use crate::state::projection3d::{
    Axis, Camera3D, VIEW_PRESET_PAIRS, ViewPreset, camera_readout, is_front_camera,
    matching_preset, triad_handles,
};
use crate::ui::theme;
use crate::ui::tokens::{self, color, font, size, stroke};

/// Axis colours of the triad (the tokens' CAD convention).
pub const AXIS_X: Color32 = color::DIAGRAM_AXIS_X;
pub const AXIS_Y: Color32 = color::DIAGRAM_AXIS_Y;
pub const AXIS_Z: Color32 = color::DIAGRAM_AXIS_Z;

/// Room for both ends of each axis (six discs of [`size::ICON`]).
const TRIAD_SIZE: f32 = 76.0;
const TRIAD_RADIUS: f32 = 27.0;

/// Where every node lands in the projected view.
pub struct Projected {
    /// Top-left of each node, world pixels.
    pub tops: HashMap<String, Pos2>,
    /// Normalised depth (0 nearest … 1 farthest) per node.
    pub depth: HashMap<String, f32>,
    /// The ground plane under the model, for the 3D grid.
    pub ground: GroundFrame,
}

pub fn project_config(cfg: &NetworkConfig, camera: Camera3D) -> Projected {
    let nodes: Vec<FluidElement> = cfg
        .nodes
        .iter()
        .map(|n| FluidElement {
            element: PositionedElement {
                id: n.id.to_string(),
                x: n.x,
                y: n.y,
                position: n.position.clone(),
            },
            kind: n.node_type,
        })
        .collect();
    let solids: Vec<PositionedElement> = cfg
        .solid_nodes
        .iter()
        .flatten()
        .map(|n| PositionedElement {
            id: n.id.to_string(),
            x: n.x,
            y: n.y,
            position: n.position.clone(),
        })
        .collect();
    let layout = physical_layout(&nodes, &solids);
    let screen = project_layout(&layout, camera);
    let ground = ground_frame(&layout);
    let mut tops = HashMap::new();
    let mut depth = HashMap::new();
    for (id, placed) in screen {
        let half = layout.half_sizes.get(&id).copied().unwrap_or(0.0);
        tops.insert(
            id.clone(),
            Pos2::new(
                (placed.projected.x - half) as f32,
                (placed.projected.y - half) as f32,
            ),
        );
        depth.insert(id, placed.t as f32);
    }
    Projected {
        tops,
        depth,
        ground,
    }
}

/// The axis triad: both ends of each axis, the positive end a filled disc
/// on a stem, the negative end a ring, so a view from below shows "−Z" facing
/// you.  The ends are drawn back to front by depth, so the one nearest the
/// viewer overlaps the others.
fn triad(ui: &mut Ui, camera: Camera3D) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(TRIAD_SIZE, TRIAD_SIZE), egui::Sense::hover());
    let handles = triad_handles(camera);
    let facing = handles[handles.len() - 1].label();
    response.on_hover_text(format!(
        "Axis orientation: yaw {} degrees, pitch {} degrees; {facing} faces you",
        camera.yaw.round(),
        camera.pitch.round()
    ));
    let centre = rect.center();
    let painter = ui.painter_at(rect);
    let ring_fill = ui.visuals().window_fill;
    for h in handles {
        let color = match h.axis {
            Axis::X => AXIS_X,
            Axis::Y => AXIS_Y,
            Axis::Z => AXIS_Z,
        };
        let tip = centre + vec2(h.at.x as f32, h.at.y as f32) * TRIAD_RADIUS;
        if h.positive {
            // An axis pointing nearly at the camera projects to almost
            // nothing; its letter alone has to carry it, so skip the stub.
            if (tip - centre).length() >= 3.0 {
                painter.line_segment([centre, tip], stroke::focus(color));
            }
            painter.circle_filled(tip, size::ICON / 2.0, color);
        } else {
            painter.circle(tip, size::ICON / 2.0, ring_fill, stroke::border(color));
        }
        painter.text(
            tip,
            Align2::CENTER_CENTER,
            h.label(),
            font::LABEL.font_id(),
            if h.positive {
                tokens::color::TEXT_INVERSE
            } else {
                color
            },
        );
    }
}

/// The orientation chrome.  Returns the preset picked, if any (the caller
/// refits the view, like the web build's `applyCameraPreset`).
pub fn controls(ui: &mut Ui, rect: Rect, camera: Camera3D) -> Option<ViewPreset> {
    let mut picked = None;
    let active = matching_preset(camera);
    Area::new(Id::unique("canvas-3d-controls"))
        .order(Order::Foreground)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(rect.left_bottom() + vec2(8.0, -48.0))
        .show(ui.ctx(), |ui| {
            crate::ui::surface::floating(ui.style())
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        triad(ui, camera);
                        ui.vertical(|ui| {
                            // Iso, then the axis views in opposite pairs: one
                            // click to any of the six sides.
                            let mut chip = |ui: &mut Ui, preset: ViewPreset| {
                                if ui
                                    .selectable_label(active == Some(preset), preset.label())
                                    .on_hover_text(preset.description())
                                    .clicked()
                                {
                                    picked = Some(preset);
                                }
                            };
                            egui::Grid::new("canvas-3d-presets")
                                .num_columns(1 + VIEW_PRESET_PAIRS.len())
                                .show(ui, |ui| {
                                    chip(ui, ViewPreset::Iso);
                                    for (a, _) in VIEW_PRESET_PAIRS {
                                        chip(ui, a);
                                    }
                                    ui.end_row();
                                    ui.label("");
                                    for (_, b) in VIEW_PRESET_PAIRS {
                                        chip(ui, b);
                                    }
                                    ui.end_row();
                                });
                            ui.label(
                                RichText::new(if is_front_camera(camera) {
                                    "Front · matches 2D".to_string()
                                } else {
                                    camera_readout(camera)
                                })
                                .small()
                                .color(theme::TEXT_2),
                            );
                            ui.label(
                                RichText::new("Drag to orbit · right-drag to pan")
                                    .small()
                                    .color(theme::TEXT_3),
                            );
                        });
                    });
                });
        });
    picked
}
