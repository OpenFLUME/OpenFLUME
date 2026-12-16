//! The findings strip (port of `FindingsStrip.tsx`): deterministic readings of
//! the solved result, shown only when there is something to say.

use egui::{RichText, Ui};
use openflume_core::result_findings::{FindingSeverity, FindingTargetKind, ResultFinding};

use crate::state::selection::Selection;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::theme;
use crate::ui::tokens::{color, space};

/// The finding's element on the diagram.
fn target(f: &ResultFinding) -> Option<Selection> {
    f.targets.first().map(|t| {
        let id = t.id.clone();
        match t.kind {
            FindingTargetKind::Node => Selection::Node(id.into()),
            FindingTargetKind::Branch => Selection::Branch(id.into()),
            FindingTargetKind::SolidNode => Selection::SolidNode(id.into()),
            FindingTargetKind::Conductor => Selection::Conductor(id.into()),
        }
    })
}

/// The severity's icon and colour (the support tints; text beside them in
/// `label`, as the status rule asks).
fn tone(s: FindingSeverity) -> (Icon, egui::Color32) {
    match s {
        FindingSeverity::Error => (Icon::Error, color::SUPPORT_ERROR),
        FindingSeverity::Warn => (Icon::Warning, color::SUPPORT_WARNING),
        FindingSeverity::Info => (Icon::Info, color::SUPPORT_INFO),
    }
}

/// The dock header's findings item: "⚠ 1 finding" in the worst finding's
/// tint, its tooltip naming every finding.  Findings are readings of the
/// *result* (sonic flow, a dominant loss); the status bar's issues count
/// is the *model*'s validation, so the two never count the same thing.  A
/// click opens the list; a row's Select shows its element on the diagram.
pub fn pill(ui: &mut Ui, findings: &[ResultFinding]) -> Option<Selection> {
    let worst = findings
        .iter()
        .map(|f| f.severity)
        .max_by_key(|s| match s {
            FindingSeverity::Info => 0,
            FindingSeverity::Warn => 1,
            FindingSeverity::Error => 2,
        })?;
    let (icon, tint) = tone(worst);
    let n = findings.len();
    let text = format!("{n} finding{}", if n == 1 { "" } else { "s" });
    let tip = std::iter::once(
        "Findings: what this run's numbers say (the status bar's issues are the model's)"
            .to_string(),
    )
    .chain(
        findings
            .iter()
            .map(|f| format!("• {}: {}", f.label, f.detail)),
    )
    .collect::<Vec<_>>()
    .join("\n");
    let mut select = None;
    let button = egui::Button::new(
        crate::ui::tokens::font::LABEL
            .rich(format!("{}  {text}", icon.glyph()))
            .color(tint),
    )
    .frame_when_inactive(false);
    let (r, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
        ui.set_min_width(crate::ui::tokens::size::FORM_CONTROL_WIDTH * 2.0);
        for f in findings {
            let (icon, tint) = tone(f.severity);
            ui.horizontal(|ui| {
                ui.label(crate::ui::tokens::font::BODY.rich(icon.glyph()).color(tint));
                ui.label(theme::text(
                    &crate::ui::tokens::font::HEADING_01,
                    &f.label,
                    color::TEXT_PRIMARY,
                ));
            });
            ui.label(theme::text(
                &crate::ui::tokens::font::HELPER,
                &f.detail,
                color::TEXT_SECONDARY,
            ));
            if let Some(t) = target(f)
                && icon_text_button(ui, Icon::Locate, "Select")
                    .on_hover_text(format!("Select {} on the diagram", f.targets[0].id))
                    .clicked()
            {
                select = Some(t);
                ui.close();
            }
        }
    });
    crate::ui::icons::relabel(&r, egui::WidgetType::Button, &text, None);
    r.on_hover_text(tip);
    select
}

pub fn show(ui: &mut Ui, findings: &[ResultFinding]) -> Option<Selection> {
    if findings.is_empty() {
        return None;
    }
    let mut select = None;
    theme::card_frame().show(ui, |ui| {
        ui.label(theme::text(
            &crate::ui::tokens::font::HEADING_01,
            "Findings",
            crate::ui::tokens::color::TEXT_PRIMARY,
        ));
        for f in findings {
            let color = match f.severity {
                FindingSeverity::Error => theme::DANGER,
                FindingSeverity::Warn => theme::WARN,
                FindingSeverity::Info => theme::INFO,
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&f.label).strong().color(color));
                ui.label(RichText::new(&f.detail).color(theme::TEXT_2));
                if let Some(t) = f.targets.first()
                    && icon_text_button(ui, Icon::Locate, "Select")
                        .on_hover_text(format!("Select {} on the diagram", t.id))
                        .clicked()
                {
                    let id = t.id.clone();
                    select = Some(match t.kind {
                        FindingTargetKind::Node => Selection::Node(id.into()),
                        FindingTargetKind::Branch => Selection::Branch(id.into()),
                        FindingTargetKind::SolidNode => Selection::SolidNode(id.into()),
                        FindingTargetKind::Conductor => Selection::Conductor(id.into()),
                    });
                }
            });
        }
    });
    ui.add_space(space::S03);
    select
}
