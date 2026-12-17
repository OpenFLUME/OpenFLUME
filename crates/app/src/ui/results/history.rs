//! The run-history panel: every recorded run, newest first, with an editable
//! name, view / diary / pin / discard actions, the baseline indicator, the
//! comparison CSV and the `.runs.json` sidecar.

use egui::{RichText, Ui};

use super::ResultsAction;
use super::widgets::pill;
use crate::state::diary_presentation::diary_indicator_text;
use crate::state::ids::safe_filename;
use crate::state::provenance::{iso_now, iso_timestamp};
use crate::state::run_comparison::comparison_csv;
use crate::state::run_history::check_run_compatibility;
use crate::state::runs_file::{runs_file_name, serialize_runs_file};
use crate::state::store::Store;
use crate::ui::icons::{Icon, icon_text_button, icon_toggle};
use crate::ui::theme;
use crate::ui::tokens::space;

#[derive(Default)]
pub struct HistoryState {
    /// The run whose name is being edited, and the draft.
    pub editing: Option<(String, String)>,
}

pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut HistoryState,
    show_diary: &mut Option<String>,
    out: &mut Vec<ResultsAction>,
) {
    let history = store.results().run_history.clone();
    if history.is_empty() {
        return;
    }
    let selected_id = store.results().selected_run_id.clone();
    let baseline_id = store.results().baseline_run_id.clone();
    let current = history
        .iter()
        .find(|r| Some(&r.id) == selected_id.as_ref())
        .cloned();
    let baseline = history
        .iter()
        .find(|r| Some(&r.id) == baseline_id.as_ref())
        .cloned();
    let running = store.results().is_running();
    let units = store.prefs.units.clone();

    ui.horizontal_wrapped(|ui| {
        if let Some(b) = &baseline {
            pill(ui, &format!("Baseline: {}", b.name), theme::INFO)
                .on_hover_text(format!("Baseline pinned: {}", b.name));
            if icon_text_button(ui, Icon::Close, "Clear baseline").clicked() {
                store.set_baseline_run_id(None);
            }
        }
        let can = current.is_some() && baseline.is_some();
        let tip = if can {
            "Download current vs baseline comparison CSV (current, baseline, delta columns)"
        } else {
            "Pin a baseline run to enable the comparison export"
        };
        if ui
            .add_enabled_ui(can, |ui| icon_text_button(ui, Icon::Csv, "Comparison CSV"))
            .inner
            .on_hover_text(tip)
            .on_disabled_hover_text(tip)
            .clicked()
            && let (Some(c), Some(b)) = (&current, &baseline)
        {
            out.push(ResultsAction::Export {
                name: format!(
                    "{}-comparison.csv",
                    safe_filename(&store.config().meta.name)
                ),
                text: comparison_csv(c, b, &units, &iso_now()),
                filter: "CSV",
                ext: "csv",
            });
        }
        if icon_text_button(ui, Icon::Save, "Save results")
            .on_hover_text("Write the recorded runs to <model>.runs.json (the portable sidecar)")
            .clicked()
        {
            out.push(ResultsAction::Export {
                name: runs_file_name(store.base()),
                text: serialize_runs_file(store.base(), &history, None),
                filter: "OpenFLUME results",
                ext: "json",
            });
        }
        if ui
            .add_enabled_ui(!running, |ui| {
                icon_text_button(ui, Icon::Delete, "Discard all")
            })
            .inner
            .clicked()
        {
            out.push(ResultsAction::DiscardAll);
        }
    });
    ui.add_space(space::S02);
    for r in history.iter().rev() {
        let selected = Some(&r.id) == selected_id.as_ref();
        let is_baseline = Some(&r.id) == baseline_id.as_ref();
        let compat = current.as_ref().map(|c| check_run_compatibility(c, r));
        let pinnable = !selected && compat.as_ref().is_some_and(|c| c.ok);
        egui::Frame::new()
            .stroke(crate::ui::tokens::stroke::border(if selected {
                crate::ui::tokens::color::BORDER_INTERACTIVE
            } else {
                crate::ui::tokens::color::BORDER_SUBTLE_00
            }))
            .corner_radius(crate::ui::tokens::radius::SURFACE)
            .inner_margin(egui::Margin::same(space::m(space::S03)))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let view = if selected { Icon::Eye } else { Icon::EyeOff };
                    if icon_toggle(
                        ui,
                        view,
                        selected,
                        if selected {
                            "Shown"
                        } else {
                            "Show this run's results"
                        },
                    )
                    .clicked()
                    {
                        store.select_run(Some(&r.id));
                    }
                    match &mut st.editing {
                        Some((id, draft)) if id == &r.id => {
                            let resp = crate::ui::components::text_edit(
                                ui,
                                egui::TextEdit::singleline(draft),
                                120.0,
                            );
                            if resp.lost_focus() {
                                if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    store.rename_run(&r.id, draft);
                                }
                                st.editing = None;
                            } else if !resp.has_focus() {
                                resp.request_focus();
                            }
                        }
                        _ => {
                            let t = if is_baseline {
                                format!("★ {}", r.name)
                            } else {
                                r.name.clone()
                            };
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(t).strong())
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text("Click to rename")
                                .clicked()
                            {
                                st.editing = Some((r.id.clone(), r.name.clone()));
                            }
                        }
                    }
                    ui.label(RichText::new(&r.summary).small().color(if r.converged {
                        theme::OK
                    } else {
                        theme::DANGER
                    }));
                    ui.label(RichText::new(r.mode.as_str()).small().color(theme::TEXT_3));
                    if let Some(v) = r.variant_id.as_deref().and_then(|v| store.variant(v)) {
                        pill(ui, &v.name, theme::INFO);
                    }
                    ui.label(
                        RichText::new(
                            iso_timestamp(r.timestamp)
                                .replace('T', " ")
                                .trim_end_matches('Z')
                                .to_string(),
                        )
                        .small()
                        .color(theme::TEXT_3),
                    )
                    .on_hover_text(format!("config {}", r.config_hash));
                });
                ui.horizontal_wrapped(|ui| {
                    if let Some(d) = &r.diary {
                        let label = format!("Diary · {}", diary_indicator_text(d));
                        if ui
                            .small_button(label)
                            .on_hover_text(format!("Show solver diary for {}", r.name))
                            .clicked()
                        {
                            store.select_run(Some(&r.id));
                            *show_diary = Some(r.id.clone());
                        }
                    }
                    let (text, tip) = if is_baseline {
                        ("Unpin baseline", "Unpin baseline".to_string())
                    } else if pinnable {
                        ("Pin baseline", "Pin as comparison baseline".to_string())
                    } else {
                        (
                            "Pin baseline",
                            compat
                                .as_ref()
                                .and_then(|c| c.reason.clone())
                                .unwrap_or_else(|| "Select a run first".into()),
                        )
                    };
                    if ui
                        .add_enabled(is_baseline || pinnable, egui::Button::new(text).small())
                        .on_hover_text(&tip)
                        .on_disabled_hover_text(&tip)
                        .clicked()
                    {
                        if is_baseline {
                            store.set_baseline_run_id(None);
                        } else {
                            store.set_baseline_run_id(Some(&r.id));
                        }
                    }
                    if ui
                        .add_enabled_ui(!running, |ui| {
                            icon_text_button(ui, Icon::Delete, "Discard")
                        })
                        .inner
                        .on_hover_text("Discard this run (records are immutable until discarded)")
                        .clicked()
                    {
                        out.push(ResultsAction::DiscardRun(r.id.clone()));
                    }
                });
            });
        ui.add_space(space::S02);
    }
}
