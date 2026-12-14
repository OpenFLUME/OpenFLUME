//! The solver diary section (port of `ConvergenceDiarySection.tsx`): outcome
//! badge, digest, meta line, the timeline collapsed to the first five events,
//! and JSON / text downloads named after the owning run.

use egui::{RichText, Ui};

use super::ResultsAction;
use super::widgets::{diary_tone_color, pill};
use crate::state::convergence_diary::{DiarySeverity, RunDiary};
use crate::state::diary_presentation::{
    DIARY_COLLAPSED_COUNT, DiaryExportContext, DiaryExportFormat, build_diary_json_export,
    build_diary_text_export, diary_accounting_text, diary_coordinate_label, diary_export_filename,
    diary_meta_text, diary_outcome_text, diary_outcome_tone, diary_timeline_slice,
};
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::theme;

/// Fold consecutive repeats are already coalesced into `count` by the collector.
pub fn show(
    ui: &mut Ui,
    diary: &RunDiary,
    context: &DiaryExportContext,
    expanded: &mut bool,
    out: &mut Vec<ResultsAction>,
) {
    ui.horizontal_wrapped(|ui| {
        pill(
            ui,
            diary_outcome_text(diary.summary.outcome),
            diary_tone_color(diary_outcome_tone(diary.summary.outcome)),
        );
        ui.label(&diary.summary.digest);
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(diary_meta_text(diary))
                .small()
                .color(theme::TEXT_3),
        );
        if diary.summary.partial == Some(true) {
            pill(ui, "partial", theme::WARN);
        }
    });
    if let Some(acc) = diary_accounting_text(diary) {
        ui.label(RichText::new(acc).small().color(theme::TEXT_3));
    }
    if diary.events.is_empty() {
        ui.label(RichText::new("No events were recorded.").color(theme::TEXT_3));
    }
    let slice = diary_timeline_slice(&diary.events, *expanded, DIARY_COLLAPSED_COUNT);
    for e in &slice.visible {
        let color = match e.severity {
            DiarySeverity::Warning => theme::WARN,
            DiarySeverity::Notice => theme::INFO,
            DiarySeverity::Info => theme::TEXT_2,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(diary_coordinate_label(&e.at))
                    .small()
                    .color(theme::TEXT_3),
            );
            ui.label(RichText::new(&e.message).color(color));
            if let Some(n) = e.count
                && n > 1
            {
                ui.label(
                    RichText::new(format!("Occurred {n} times"))
                        .small()
                        .color(theme::TEXT_3),
                );
            }
        });
    }
    if slice.hidden_count > 0 {
        ui.label(
            RichText::new(format!(
                "{} more event{} hidden",
                slice.hidden_count,
                if slice.hidden_count == 1 { "" } else { "s" }
            ))
            .small()
            .color(theme::TEXT_3),
        );
    }
    ui.horizontal(|ui| {
        if diary.events.len() > DIARY_COLLAPSED_COUNT {
            let label = if *expanded {
                "Show fewer".to_string()
            } else {
                format!("Show all {} events", diary.events.len())
            };
            if ui.small_button(label).clicked() {
                *expanded = !*expanded;
            }
        }
        if icon_text_button(ui, Icon::Download, "Download JSON").clicked()
            && let Ok(text) = serde_json::to_string_pretty(&build_diary_json_export(diary, context))
        {
            out.push(ResultsAction::Export {
                name: diary_export_filename(diary, DiaryExportFormat::Json, context),
                text,
                filter: "JSON",
                ext: "json",
            });
        }
        if icon_text_button(ui, Icon::Download, "Download text").clicked() {
            out.push(ResultsAction::Export {
                name: diary_export_filename(diary, DiaryExportFormat::Txt, context),
                text: build_diary_text_export(diary, context),
                filter: "Text",
                ext: "txt",
            });
        }
    });
}
