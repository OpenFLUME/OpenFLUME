//! The findings strip (port of `FindingsStrip.tsx`): deterministic readings of
//! the solved result, shown only when there is something to say.

use egui::{RichText, Ui};
use openflume_core::result_findings::{FindingSeverity, FindingTargetKind, ResultFinding};

use crate::state::selection::Selection;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::theme;

pub fn show(ui: &mut Ui, findings: &[ResultFinding]) -> Option<Selection> {
    if findings.is_empty() {
        return None;
    }
    let mut select = None;
    egui::Frame::new()
        .stroke(theme::stroke(1.0, theme::LINE_1))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.label(RichText::new("Findings").strong());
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
    ui.add_space(8.0);
    select
}
