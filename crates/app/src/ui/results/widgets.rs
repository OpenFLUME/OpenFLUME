//! Small shared widgets of the Results tab.

use egui::{Color32, RichText, Ui};

use crate::state::analysis_shell::RunStripTone;
use crate::state::diary_presentation::DiaryOutcomeTone;
use crate::ui::icons::{Icon, relabel};
use crate::ui::theme;

pub fn tone_color(tone: RunStripTone) -> Color32 {
    match tone {
        RunStripTone::Ok => theme::OK,
        RunStripTone::Warn => theme::WARN,
        RunStripTone::Danger => theme::DANGER,
        RunStripTone::Info => theme::INFO,
        RunStripTone::Muted => theme::TEXT_3,
    }
}

pub fn diary_tone_color(tone: DiaryOutcomeTone) -> Color32 {
    match tone {
        DiaryOutcomeTone::Ok => theme::OK,
        DiaryOutcomeTone::Info => theme::INFO,
        DiaryOutcomeTone::Muted => theme::TEXT_3,
        DiaryOutcomeTone::Warn => theme::WARN,
        DiaryOutcomeTone::Danger => theme::DANGER,
    }
}

/// A small coloured pill.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .small()
                .color(color)
                .background_color(theme::with_alpha(color, 30)),
        )
        .sense(egui::Sense::hover()),
    )
}

/// A banner line: tinted frame with text.
pub fn banner(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(theme::with_alpha(color, 28))
        .stroke(theme::stroke(1.0, theme::with_alpha(color, 120)))
        .corner_radius(theme::CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(theme::TEXT_1));
        });
    ui.add_space(theme::SPACE_MD);
}

/// A titled, collapsible section with an optional badge.  Returns the content
/// closure's result when open.
pub fn disclosure<R>(
    ui: &mut Ui,
    title: &str,
    badge: Option<(&str, Color32)>,
    open: &mut bool,
    content: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let mut out = None;
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let arrow = if *open {
                Icon::CaretDown
            } else {
                Icon::CaretRight
            };
            let r = ui.add(
                egui::Label::new(RichText::new(arrow.with(title)).strong())
                    .sense(egui::Sense::click()),
            );
            relabel(&r, egui::WidgetType::CollapsingHeader, title, Some(*open));
            if r.clicked() {
                *open = !*open;
            }
            if let Some((b, c)) = badge {
                pill(ui, b, c);
            }
        });
        if *open {
            ui.add_space(theme::SPACE_MD);
            out = Some(content(ui));
        }
    });
    ui.add_space(theme::SPACE_MD);
    out
}

/// One labelled run statistic.
pub fn fact(ui: &mut Ui, label: &str, value: &str, color: Option<Color32>) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(label.to_uppercase())
                .small()
                .color(theme::TEXT_3),
        );
        ui.label(RichText::new(value).color(color.unwrap_or(theme::TEXT_1)));
    });
}

/// A centred placeholder: the design system's empty state (an icon and
/// one line of guidance; the line is also its headline's place).
pub fn empty_state(ui: &mut Ui, icon: Icon, message: &str) {
    empty_state_with(ui, icon, message, |_| {});
}

/// [`empty_state`] with its action centred under the line (a view with no
/// series: "Add series").
pub fn empty_state_with(ui: &mut Ui, icon: Icon, message: &str, action: impl FnOnce(&mut Ui)) {
    ui.add_space(crate::ui::tokens::space::S04);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(icon.glyph())
                .font(crate::ui::tokens::font::icon(
                    crate::ui::tokens::size::CONTROL_SM,
                ))
                .color(crate::ui::tokens::color::ICON_SECONDARY),
        );
        ui.add_space(crate::ui::tokens::space::S03);
        ui.label(theme::text(
            &crate::ui::tokens::font::BODY,
            message,
            crate::ui::tokens::color::TEXT_HELPER,
        ));
        ui.add_space(crate::ui::tokens::space::S03);
        action(ui);
    });
    ui.add_space(crate::ui::tokens::space::S04);
}
