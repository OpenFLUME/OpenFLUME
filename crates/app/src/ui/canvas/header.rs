//! The canvas header (Fluid and Mode chips, the next-step pill) and the
//! empty-canvas start card.

use egui::{Align2, Area, Frame, Id, Order, Rect, RichText, Ui, WidgetType, vec2};
use openflume_core::schema::{FluidModelKind, FluidSpec, SolveMode};

use super::CanvasRequest;
use crate::state::examples::example_groups;
use crate::state::fluids_ui::{fluid_spec_label, model_preset, spec_for_model};
use crate::state::next_step::{NextAction, NextTone, next_step};
use crate::state::problem_templates::problem_templates;
use crate::state::store::Store;
use crate::state::workspace::{AppTab, SettingsTab};
use crate::ui::icons::{Icon, relabel};
use crate::ui::theme;

/// Height of the header strip above the canvas.
pub const HEADER_HEIGHT: f32 = 32.0;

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

fn chip_button(text: String) -> egui::Button<'static> {
    egui::Button::new(RichText::new(format!("{text}  {}", Icon::CaretDown.glyph())).size(12.0))
        .corner_radius(10.0)
        .fill(theme::BG_2)
        .stroke(theme::stroke(1.0, theme::LINE_2))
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
    ui.painter().rect_filled(rect, 0.0, theme::BG_1);
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        theme::stroke(1.0, theme::LINE_1),
    );
    // The chips take the first row; a second row, when there is one, holds
    // the colour controls.
    let first = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_HEIGHT));
    let inner = first.shrink2(vec2(8.0, 4.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("Fluid").size(11.0).color(theme::TEXT_3));
            let fluid = fluid_chip_label(&store.config().fluid);
            let (r, _) = egui::containers::menu::MenuButton::from_button(chip_button(
                fluid.clone(),
            ))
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

            ui.add_space(4.0);
            ui.label(RichText::new("Mode").size(11.0).color(theme::TEXT_3));
            let mode = store.config().settings.mode;
            let mode_label = match mode {
                SolveMode::Steady => "Steady",
                SolveMode::Transient => "Transient",
            };
            let (r, _) = egui::containers::menu::MenuButton::from_button(chip_button(
                mode_label.to_string(),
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

            ui.add_space(4.0);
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
    let color = match step.tone {
        NextTone::Todo => theme::WARN,
        NextTone::Problem => theme::DANGER,
        NextTone::Ready => theme::OK,
        NextTone::Busy => theme::INFO,
    };
    let shown = if step.action == NextAction::Run {
        format!("{}  {}", step.text, Icon::Play.glyph())
    } else {
        step.text.clone()
    };
    let max_w = ui.available_width().max(40.0);
    let mut job =
        egui::text::LayoutJob::simple_singleline(shown, egui::FontId::proportional(12.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w - 20.0);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let r = ui.add(
        egui::Button::new(galley)
            .corner_radius(10.0)
            .fill(theme::with_alpha(color, 28))
            .stroke(theme::stroke(1.0, theme::with_alpha(color, 120))),
    );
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

/// The start card over an empty canvas: open an example, start from a
/// template, or the three steps of drawing your own.
pub fn start_card(ui: &mut Ui, rect: Rect, requests: &mut Vec<CanvasRequest>) {
    let margin = theme::CARD_MARGIN as f32 + 6.0;
    let width = (rect.width() - 32.0 - 2.0 * margin).clamp(180.0, 520.0);
    Area::new(Id::new("canvas-start-card"))
        .order(Order::Middle)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(rect.center())
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style())
                .inner_margin(margin)
                .corner_radius(theme::CARD_RADIUS)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.label(RichText::new("Build a flow network").size(20.0));
                    ui.label(
                        RichText::new("Start from a worked case, or draw your own in three steps.")
                            .color(theme::TEXT_2),
                    );
                    ui.add_space(theme::SPACE_MD);
                    ui.horizontal_wrapped(|ui| {
                        ui.menu_button(
                            RichText::new(Icon::Examples.with("Open an example")).size(13.0),
                            |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(360.0)
                                    .show(ui, |ui| {
                                        for (group, list) in example_groups() {
                                            ui.label(
                                                RichText::new(group).small().color(theme::TEXT_3),
                                            );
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
                            RichText::new(Icon::New.with("Start from a template")).size(13.0),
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
                    ui.add_space(theme::SPACE_MD);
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
                            let (r, _) =
                                ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
                            ui.painter().circle_stroke(
                                r.center(),
                                9.0,
                                theme::stroke(1.0, theme::LINE_FOCUS),
                            );
                            ui.painter().text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                n,
                                egui::FontId::proportional(11.0),
                                theme::TEXT_2,
                            );
                            ui.label(RichText::new(step).size(13.0));
                            ui.label(RichText::new(hint).size(11.0).color(theme::TEXT_3));
                        });
                    }
                });
        });
}
