//! The canvas header (Fluid and Mode chips, the next-step pill) and the
//! empty-canvas start card.

use egui::{Align2, Area, Id, Order, Rect, Ui, WidgetType, vec2};
use openflume_core::schema::{FluidModelKind, FluidSpec, SolveMode};

use super::CanvasRequest;
use crate::state::examples::example_groups;
use crate::state::fluids_ui::{fluid_spec_label, model_preset, spec_for_model};
use crate::state::next_step::{NextAction, NextTone, next_step};
use crate::state::problem_templates::problem_templates;
use crate::state::store::Store;
use crate::state::workspace::{AppTab, SettingsTab};
use crate::ui::components::{self as c, TagKind};
use crate::ui::icons::{Icon, relabel};
use crate::ui::theme;
use crate::ui::tokens::{color, font, radius, size, space, stroke};

/// Height of the header strip above the canvas (`CONTROL_SM`).
pub const HEADER_HEIGHT: f32 = size::CONTROL_SM;

/// What the Fluid chip calls the default fluid.
fn fluid_chip_label(spec: &FluidSpec) -> String {
    match (spec.preset, model_preset(spec.model)) {
        (Some(_), Some((_, label))) => label.to_string(),
        _ => fluid_spec_label(spec),
    }
}

/// The chip choices: each analytic model's preset, then a real fluid and a
/// coolant to start from (everything else lives in Setup → Fluids).
fn fluid_choices() -> Vec<(String, FluidSpec)> {
    [
        (FluidModelKind::Incompressible, "Water (incompressible)"),
        (FluidModelKind::IdealGas, "Air (ideal gas)"),
        (
            FluidModelKind::ExpandableLiquid,
            "Water, expandable (liquid with compressibility)",
        ),
        (FluidModelKind::RealFluid, "Nitrogen (real fluid)"),
        (
            FluidModelKind::IncompCoolant,
            "Propylene glycol 40 % (coolant)",
        ),
    ]
    .into_iter()
    .map(|(m, label)| (label.to_string(), spec_for_model(m)))
    .collect()
}

/// The header strip: `Fluid [Water ▾]  Mode [Steady ▾]  (next step)`.
/// Returns the screen x where its content ends (the colour chips take the
/// free right side).
pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    issues: &[String],
    busy: bool,
    requests: &mut Vec<CanvasRequest>,
) -> f32 {
    let rect = ui.max_rect();
    // The header sits on the canvas's layer, a hairline under it.
    ui.painter()
        .rect_filled(rect, radius::NONE, color::BACKGROUND);
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        stroke::border(color::BORDER_SUBTLE_00),
    );
    // The chips take the first row; a second row, when there is one, holds
    // the colour controls.
    let first = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_HEIGHT));
    let inner = first.shrink2(vec2(space::S03, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = space::S03;
            ui.label(theme::text(&font::LABEL, "Fluid", color::TEXT_HELPER));
            let fluid = fluid_chip_label(&store.config().fluid);
            let (r, _) = egui::containers::menu::MenuButton::from_button(c::select_button(&fluid))
                .ui(ui, |ui| {
                    for (label, spec) in fluid_choices() {
                        let current = store.config().fluid.model == spec.model
                            && store.config().fluid.preset == spec.preset
                            && (spec.preset.is_some() || store.config().fluid == spec);
                        if ui.selectable_label(current, label).clicked() {
                            if store.config().fluid != spec {
                                store.update_fluid(|f| *f = spec);
                            }
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("More in Setup → Fluids…").clicked() {
                        store.set_settings_tab(SettingsTab::Fluids);
                        store.set_active_tab(AppTab::Config);
                        ui.close();
                    }
                });
            relabel(&r, WidgetType::Button, &format!("Fluid: {fluid}"), None);
            r.on_hover_text("The default working fluid (Setup → Fluids has every option)");

            ui.add_space(space::S02);
            ui.label(theme::text(&font::LABEL, "Mode", color::TEXT_HELPER));
            let mode = store.config().settings.mode;
            let mode_label = match mode {
                SolveMode::Steady => "Steady",
                SolveMode::Transient => "Transient",
            };
            let (r, _) = egui::containers::menu::MenuButton::from_button(c::select_button(
                mode_label,
            ))
            .ui(ui, |ui| {
                for (m, label) in [
                    (SolveMode::Steady, "Steady"),
                    (SolveMode::Transient, "Transient"),
                ] {
                    if ui.selectable_label(mode == m, label).clicked() {
                        if mode != m {
                            store.update_settings(|s| s.mode = m);
                        }
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Solver settings in Setup…").clicked() {
                    store.set_settings_tab(SettingsTab::Solver);
                    store.set_active_tab(AppTab::Config);
                    ui.close();
                }
            });
            relabel(&r, WidgetType::Button, &format!("Mode: {mode_label}"), None);
            r.on_hover_text(
                "Steady state, or a transient over time (Setup → Solver for dt, end time)",
            );

            ui.add_space(space::S02);
            next_step_pill(ui, store, issues, busy, requests);
            ui.min_rect().right()
        })
        .inner
    })
    .inner
}

fn next_step_pill(
    ui: &mut Ui,
    store: &mut Store,
    issues: &[String],
    busy: bool,
    requests: &mut Vec<CanvasRequest>,
) {
    let step = next_step(store.config(), issues, busy);
    // Carbon's tag colours: green when it can run, red for a problem, the
    // accent while solving and gray for the next thing to do.
    let kind = match step.tone {
        NextTone::Todo => TagKind::Gray,
        NextTone::Problem => TagKind::Red,
        NextTone::Ready => TagKind::Green,
        NextTone::Busy => TagKind::Accent,
    };
    let shown = if step.action == NextAction::Run {
        format!("{}  {}", step.text, Icon::Play.glyph())
    } else {
        step.text.clone()
    };
    let r = c::tag_button(ui, kind, &shown, ui.available_width());
    relabel(&r, WidgetType::Button, &step.text, None);
    let tip = match &step.action {
        NextAction::Run => "Run the model (Ctrl/Cmd+Enter)".to_string(),
        NextAction::ShowParts => "Show the Parts panel".to_string(),
        NextAction::Select(_) => format!("{} — click to select it", step.text),
        NextAction::ShowIssues => format!(
            "{} issue{} to fix — click to list them",
            issues.len(),
            if issues.len() == 1 { "" } else { "s" }
        ),
        NextAction::None => step.text.clone(),
    };
    if r.on_hover_text(tip).clicked() {
        match step.action {
            NextAction::Run => requests.push(CanvasRequest::Run),
            NextAction::ShowParts => requests.push(CanvasRequest::ShowParts),
            NextAction::ShowIssues => requests.push(CanvasRequest::ShowIssues),
            NextAction::Select(sel) => store.jump_to(sel),
            NextAction::None => {}
        }
    }
}

/// The start card's width range (it is centred over the canvas).
const START_CARD_MIN_WIDTH: f32 = 180.0;
const START_CARD_MAX_WIDTH: f32 = 520.0;

/// The start card over an empty canvas: open an example, start from a
/// template, or the three steps of drawing your own.
pub fn start_card(ui: &mut Ui, rect: Rect, requests: &mut Vec<CanvasRequest>) {
    let margin = space::S05;
    let width = (rect.width() - space::S07 - 2.0 * margin)
        .clamp(START_CARD_MIN_WIDTH, START_CARD_MAX_WIDTH);
    Area::new(Id::new("canvas-start-card"))
        .order(Order::Middle)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(rect.center())
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            crate::ui::surface::floating(ui.style())
                .inner_margin(margin)
                .corner_radius(radius::SURFACE)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.label(theme::text(
                        &font::HEADING_03,
                        "Build a flow network",
                        color::TEXT_PRIMARY,
                    ));
                    ui.label(theme::text(
                        &font::BODY,
                        "Start from a worked case, or draw your own in three steps.",
                        color::TEXT_SECONDARY,
                    ));
                    ui.add_space(space::S05);
                    ui.horizontal_wrapped(|ui| {
                        ui.menu_button(
                            font::BODY.rich(Icon::Examples.with("Open an example")),
                            |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(size::MENU_MAX_HEIGHT)
                                    .show(ui, |ui| {
                                        for (group, list) in example_groups() {
                                            ui.label(theme::text(
                                                &font::LABEL,
                                                group,
                                                color::TEXT_HELPER,
                                            ));
                                            for e in list {
                                                if ui.button(&e.name).clicked() {
                                                    requests.push(CanvasRequest::LoadExample(
                                                        e.name.clone(),
                                                    ));
                                                    ui.close();
                                                }
                                            }
                                        }
                                    });
                            },
                        );
                        ui.menu_button(
                            font::BODY.rich(Icon::New.with("Start from a template")),
                            |ui| {
                                for t in problem_templates() {
                                    if ui.button(&t.label).on_hover_text(t.description).clicked() {
                                        requests.push(CanvasRequest::NewTemplate(t.id.clone()));
                                        ui.close();
                                    }
                                }
                            },
                        );
                    });
                    ui.add_space(space::S05);
                    for (n, step, hint) in [
                        (
                            "1",
                            "Drag a Boundary from Parts onto the canvas",
                            "or press B",
                        ),
                        (
                            "2",
                            "Drag from its port into empty space",
                            "adds a Pipe and a node in one move",
                        ),
                        (
                            "3",
                            "Set the boundary pressures, then Run",
                            "Ctrl/Cmd+Enter runs",
                        ),
                    ] {
                        ui.horizontal_wrapped(|ui| {
                            let (r, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(size::CONTROL_XS),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_stroke(
                                r.center(),
                                size::CONTROL_XS / 2.0 - stroke::BORDER,
                                stroke::border(color::BORDER_STRONG_01),
                            );
                            ui.painter().text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                n,
                                font::LABEL.font_id(),
                                color::TEXT_SECONDARY,
                            );
                            ui.label(theme::text(&font::BODY, step, color::TEXT_PRIMARY));
                            ui.label(theme::text(&font::LABEL, hint, color::TEXT_HELPER));
                        });
                    }
                });
        });
}
