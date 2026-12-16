//! The findings strip (port of `FindingsStrip.tsx`): deterministic readings of
//! the solved result, shown only when there is something to say.

use egui::{RichText, Ui};
use openflume_core::result_findings::{FindingSeverity, FindingTargetKind, ResultFinding};

use crate::state::selection::Selection;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::theme;
use crate::ui::tokens::space;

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
                        FindingTargetKind::Node => Selection::Node(id),
                        FindingTargetKind::Branch => Selection::Branch(id),
                        FindingTargetKind::SolidNode => Selection::SolidNode(id),
                        FindingTargetKind::Conductor => Selection::Conductor(id),
                    });
                }
            });
        }
    });
    ui.add_space(space::S03);
    select
}
