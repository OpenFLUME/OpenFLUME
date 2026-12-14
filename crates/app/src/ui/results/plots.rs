//! The plots panel (port of `ResultPlots.tsx`, `PlotChannelPicker.tsx` and the
//! interactive part of `ChannelExplorer.tsx`): plot tabs, the channel picker, the
//! x-axis / path / compare controls, and the stacked charts.

use egui::{Id, RichText, Ui};
use openflume_core::schema::{NetworkConfig, SolidKind};

use super::ResultsAction;
use super::chart::{self, ChartState, CursorMove};
use crate::state::channel_explorer::{format_channel_value, matches_query};
use crate::state::channels::{
    ChannelDescriptor, ChannelEntity, ResultMode, group_channels_by_quantity, resolve_channel_at,
    selection_for_channel,
};
use crate::state::entity_summary::GlyphSpec;
use crate::state::plot_view::{
    ComparableRun, PlotView, PlotViewInputs, available_presets, build_plot_view, preset_keys,
};
use crate::state::provenance::{iso_now, provenance_comment_lines, provenance_footer};
use crate::state::result_plots::{
    PLOT_COMPARE_CAP, PlotXAxis, ResultPlot, add_plot_channels as _add, derive_plot_name,
    plot_channels, set_plot_channels, toggle_compare_run, toggle_plot_channel, x_axes_for,
};
use crate::state::run_history::RunRecord;
use crate::state::solve::SolveOutput;
use crate::state::store::Store;
use crate::ui::{canvas_glyph, theme};

#[derive(Default)]
pub struct PlotsState {
    pub query: String,
    /// Restrict the picker to one element kind.
    pub filter: Option<ChannelEntity>,
    /// Sort the picker by element rather than quantity.
    pub by_element: bool,
    pub rename: Option<(String, String)>,
    pub charts: std::collections::HashMap<String, ChartState>,
}

fn glyph_for(config: &NetworkConfig, d: &ChannelDescriptor) -> GlyphSpec {
    let id = d.channel.id.as_str();
    match d.channel.entity {
        ChannelEntity::Node => GlyphSpec::Node {
            boundary: config
                .nodes
                .iter()
                .find(|n| n.id == id)
                .is_some_and(|n| n.node_type == openflume_core::schema::NodeKind::Boundary),
        },
        ChannelEntity::Branch => GlyphSpec::Branch {
            component: config
                .branches
                .iter()
                .find(|b| b.id == id)
                .map(|b| b.component.type_name().to_string())
                .unwrap_or_default(),
        },
        ChannelEntity::SolidNode => GlyphSpec::SolidNode {
            ambient: config
                .solid_nodes
                .iter()
                .flatten()
                .find(|n| n.id == id)
                .is_some_and(|n| n.solid_type == SolidKind::Ambient),
        },
        ChannelEntity::Conductor => GlyphSpec::Conductor {
            kind: String::new(),
        },
    }
}

/// Everything the panel reads from the displayed run.
pub struct PlotsInput<'a> {
    pub config: &'a NetworkConfig,
    pub result: &'a SolveOutput,
    pub inventory: &'a [ChannelDescriptor],
    pub baseline: Option<&'a RunRecord>,
    pub comparable: &'a [&'a RunRecord],
    pub primary_run_name: Option<&'a str>,
    pub model_name: &'a str,
}

fn commit(store: &mut Store, mut plot: ResultPlot, inventory: &[ChannelDescriptor]) {
    if !plot.renamed {
        let chans = plot_channels(&plot, inventory);
        plot.name = derive_plot_name(plot.x_axis, &chans);
    }
    store.update_result_plot(plot);
}

pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    inp: &PlotsInput<'_>,
    out: &mut Vec<ResultsAction>,
) {
    let mode = match inp.result {
        SolveOutput::Steady(_) => ResultMode::Steady,
        SolveOutput::Transient(_) => ResultMode::Transient,
    };
    // The first plot opens empty so there is something to fill.
    if store.results().plots.is_empty() {
        store.add_result_plot(mode);
    }
    // ── tabs ────────────────────────────────────────────────────────────
    let plots = store.results().plots.clone();
    let active_id = store
        .results()
        .active_plot_id
        .clone()
        .unwrap_or_else(|| plots[0].id.clone());
    ui.horizontal_wrapped(|ui| {
        for p in &plots {
            let active = p.id == active_id;
            if let Some((id, draft)) = &mut st.rename
                && id == &p.id
            {
                let r = ui.add(
                    egui::TextEdit::singleline(draft)
                        .desired_width(110.0)
                        .id(Id::new(("plot-rename", &p.id))),
                );
                if r.lost_focus() {
                    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let name = draft.trim().to_string();
                    if !escape && !name.is_empty() {
                        let mut np = p.clone();
                        np.name = name;
                        np.renamed = true;
                        store.update_result_plot(np);
                    }
                    st.rename = None;
                } else if !r.has_focus() {
                    r.request_focus();
                }
                continue;
            }
            let r = ui
                .selectable_label(active, &p.name)
                .on_hover_text(format!("{} — double-click to rename", p.name));
            if r.clicked() {
                store.set_active_result_plot(&p.id);
            }
            if r.double_clicked() {
                st.rename = Some((p.id.clone(), p.name.clone()));
            }
            if plots.len() > 1
                && ui
                    .small_button("×")
                    .on_hover_text(format!("Close {}", p.name))
                    .clicked()
            {
                store.remove_result_plot(&p.id);
            }
        }
        if ui.button("+ Plot").on_hover_text("New plot").clicked() {
            store.add_result_plot(mode);
        }
    });
    let plot = store
        .results()
        .plots
        .iter()
        .find(|p| Some(&p.id) == store.results().active_plot_id.as_ref())
        .or_else(|| store.results().plots.first())
        .cloned()
        .expect("a plot exists");
    ui.add_space(6.0);

    // ── the view model ──────────────────────────────────────────────────
    let units = store.prefs.units.clone();
    let sig = store.prefs.sig_figs;
    let time_index = store.results().time_index;
    let compar: Vec<ComparableRun> = inp
        .comparable
        .iter()
        .map(|r| ComparableRun {
            id: r.id.clone(),
            name: r.name.clone(),
            config: &r.config,
            result: &r.result,
        })
        .collect();
    let baseline = inp.baseline.map(|r| ComparableRun {
        id: "baseline".into(),
        name: r.name.clone(),
        config: &r.config,
        result: &r.result,
    });
    let view = build_plot_view(&PlotViewInputs {
        config: inp.config,
        result: inp.result,
        plot: &plot,
        inventory: inp.inventory,
        time_index,
        units: &units,
        baseline,
        comparable: &compar,
        primary_run_name: inp.primary_run_name,
    });
    let plot = view.plot.clone();

    let total_w = ui.available_width();
    let picker_w = 280.0;
    ui.horizontal_top(|ui| {
        // ── channel picker ──────────────────────────────────────────────
        ui.allocate_ui_with_layout(
            egui::vec2(picker_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(picker_w);
                picker(ui, store, st, inp, &plot, mode, time_index, &units, sig);
            },
        );
        ui.separator();
        let plot_w = (total_w - picker_w - 24.0).max(240.0);
        ui.allocate_ui_with_layout(
            egui::vec2(plot_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(plot_w);
                // compare row
                if !compar.is_empty() {
                    compare_row(ui, store, &plot, inp, &compar, &view);
                }
                axis_controls(ui, store, &plot, &view, mode, inp.inventory);
                if let Some(m) = &view.empty_message {
                    ui.add_space(8.0);
                    ui.label(RichText::new(m).color(theme::TEXT_3));
                    return;
                }
                for note in [&view.skipped_note, &view.cap_note, &view.ordinal_note]
                    .into_iter()
                    .flatten()
                {
                    ui.label(RichText::new(note).small().color(theme::TEXT_3));
                }
                let Some(spec) = &view.chart else { return };
                let cs = st.charts.entry(plot.id.clone()).or_default();
                // The transient cursor is the scrubber's sample.
                let cursor_x = spec
                    .x_is_time
                    .then(|| {
                        let n = spec.x.len();
                        (n > 0).then(|| spec.x[time_index.unwrap_or(n - 1).min(n - 1)])
                    })
                    .flatten();
                let config = inp.config;
                let model_name = inp.model_name;
                let outcome = chart::show(
                    ui,
                    spec,
                    &plot.id,
                    cs,
                    cursor_x,
                    230.0,
                    &|| provenance_comment_lines(config, &iso_now()),
                    &|| provenance_footer(config, &iso_now()),
                    model_name,
                );
                if let Some(x) = outcome.clicked_x
                    && spec.x_is_time
                    && let Some(i) = nearest_index(&spec.x, x)
                {
                    store.set_time_index(Some(i));
                }
                if let Some(mv) = outcome.cursor_move
                    && spec.x_is_time
                {
                    let n = spec.x.len();
                    let cur = time_index.unwrap_or(n.saturating_sub(1));
                    let next = match mv {
                        CursorMove::Left => cur.saturating_sub(1),
                        CursorMove::Right => (cur + 1).min(n.saturating_sub(1)),
                        CursorMove::Home => 0,
                        CursorMove::End => n.saturating_sub(1),
                    };
                    store.set_time_index(Some(next));
                }
                if let Some(sel) = outcome.locate {
                    out.push(ResultsAction::Locate(sel));
                }
                if let Some((name, text, filter, ext)) = outcome.export {
                    out.push(ResultsAction::Export {
                        name,
                        text,
                        filter,
                        ext,
                    });
                }
            },
        );
    });
}

fn nearest_index(xs: &[f64], x: f64) -> Option<usize> {
    xs.iter()
        .enumerate()
        .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
        .map(|(i, _)| i)
}

fn axis_controls(
    ui: &mut Ui,
    store: &mut Store,
    plot: &ResultPlot,
    view: &PlotView,
    mode: ResultMode,
    inventory: &[ChannelDescriptor],
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("X axis").small().color(theme::TEXT_3));
        let mut axis = plot.x_axis;
        egui::ComboBox::from_id_salt(("plot-x-axis", &plot.id))
            .selected_text(plot.x_axis.label())
            .show_ui(ui, |ui| {
                for a in x_axes_for(mode) {
                    ui.selectable_value(&mut axis, a.id, a.label)
                        .on_hover_text(a.hint);
                }
            });
        if axis != plot.x_axis {
            commit(
                store,
                ResultPlot {
                    x_axis: axis,
                    ..plot.clone()
                },
                inventory,
            );
        }
        if plot.x_axis == PlotXAxis::Station && !view.paths.is_empty() {
            ui.label(RichText::new("Path").small().color(theme::TEXT_3));
            let current = view
                .paths
                .iter()
                .find(|p| Some(&p.id) == view.path_id.as_ref());
            let mut chosen: Option<String> = None;
            egui::ComboBox::from_id_salt(("plot-path", &plot.id))
                .selected_text(current.map_or("—".to_string(), path_label))
                .show_ui(ui, |ui| {
                    for p in &view.paths {
                        if ui
                            .selectable_label(Some(&p.id) == view.path_id.as_ref(), path_label(p))
                            .clicked()
                        {
                            chosen = Some(p.id.clone());
                        }
                    }
                });
            if let Some(id) = chosen {
                commit(
                    store,
                    ResultPlot {
                        path_id: Some(id),
                        ..plot.clone()
                    },
                    inventory,
                );
            }
        }
    });
}

fn path_label(p: &crate::state::flow_path::FlowPath) -> String {
    format!(
        "{}{}",
        p.label,
        if p.kind == crate::state::flow_path::FlowPathKind::Circuit {
            " (loop)"
        } else {
            ""
        }
    )
}

fn compare_row(
    ui: &mut Ui,
    store: &mut Store,
    plot: &ResultPlot,
    inp: &PlotsInput<'_>,
    compar: &[ComparableRun],
    view: &PlotView,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Results").small().color(theme::TEXT_3));
        if let Some(n) = inp.primary_run_name {
            super::widgets::pill(ui, n, theme::ACCENT_HOVER);
        }
        for id in &plot.compare_run_ids {
            let Some(run) = compar.iter().find(|r| &r.id == id) else {
                continue;
            };
            super::widgets::pill(ui, &run.name, theme::INFO);
            if ui
                .small_button("×")
                .on_hover_text(format!("Stop comparing {}", run.name))
                .clicked()
            {
                commit(store, toggle_compare_run(plot, id), inp.inventory);
            }
        }
        let at_cap = plot.compare_run_ids.len() >= PLOT_COMPARE_CAP;
        let mut pick: Option<String> = None;
        ui.add_enabled_ui(!at_cap, |ui| {
            egui::ComboBox::from_id_salt(("plot-compare-add", &plot.id))
                .selected_text("+ Compare run…")
                .show_ui(ui, |ui| {
                    for r in compar
                        .iter()
                        .filter(|r| !plot.compare_run_ids.contains(&r.id))
                    {
                        if ui.selectable_label(false, &r.name).clicked() {
                            pick = Some(r.id.clone());
                        }
                    }
                })
                .response
                .on_hover_text(if at_cap {
                    format!("At most {PLOT_COMPARE_CAP} runs can be compared on one plot")
                } else {
                    "Overlay another run's values for these same channels".into()
                });
        });
        if let Some(id) = pick {
            commit(store, toggle_compare_run(plot, &id), inp.inventory);
        }
        if !view.empty_overlays.is_empty() {
            ui.label(
                RichText::new(format!(
                    "{} has nothing to draw on this axis.",
                    view.empty_overlays.join(", ")
                ))
                .small()
                .color(theme::WARN),
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn picker(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    inp: &PlotsInput<'_>,
    plot: &ResultPlot,
    mode: ResultMode,
    time_index: Option<usize>,
    units: &crate::state::units::UnitPreferences,
    sig: usize,
) {
    let value_text = |d: &ChannelDescriptor| -> String {
        match resolve_channel_at(Some(inp.result), &d.channel, time_index) {
            Some(v) => format_channel_value(v, d.quantity, Some(units), sig),
            None => "—".into(),
        }
    };
    // Plotted block.
    let plotted = plot_channels(plot, inp.inventory);
    if !plotted.is_empty() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Plotted ({})", plotted.len())).strong());
            if ui
                .small_button("Clear")
                .on_hover_text("Remove every channel from this plot")
                .clicked()
            {
                commit(store, set_plot_channels(plot, &[]), inp.inventory);
            }
        });
        for d in plotted.iter().take(12) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&d.label).small());
                ui.label(RichText::new(value_text(d)).small().color(theme::TEXT_3));
                if ui
                    .small_button("×")
                    .on_hover_text(format!("{} — remove from this plot", d.label))
                    .clicked()
                {
                    commit(store, toggle_plot_channel(plot, &d.key), inp.inventory);
                }
            });
        }
        if plotted.len() > 12 {
            ui.label(
                RichText::new(format!("… and {} more", plotted.len() - 12))
                    .small()
                    .color(theme::TEXT_3),
            );
        }
        ui.separator();
    }
    ui.add(
        egui::TextEdit::singleline(&mut st.query)
            .hint_text("Search channels…")
            .desired_width(f32::INFINITY),
    );
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("picker-filter")
            .selected_text(st.filter.map_or("All types", |e| e.group_label()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut st.filter, None, "All types");
                for e in crate::state::channels::ENTITY_KINDS {
                    ui.selectable_value(&mut st.filter, Some(e), e.group_label());
                }
            });
        egui::ComboBox::from_id_salt("picker-sort")
            .selected_text(if st.by_element { "Element" } else { "Quantity" })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut st.by_element, false, "Quantity");
                ui.selectable_value(&mut st.by_element, true, "Element");
            });
    });
    // Presets.
    let presets = available_presets(inp.inventory, mode);
    if !presets.is_empty() {
        let mut chosen = None;
        egui::ComboBox::from_id_salt("plot-channel-preset")
            .selected_text("or plot a whole set…")
            .show_ui(ui, |ui| {
                for p in &presets {
                    if ui.selectable_label(false, p.label).clicked() {
                        chosen = Some(*p);
                    }
                }
            });
        if let Some(p) = chosen {
            commit(
                store,
                set_plot_channels(plot, &preset_keys(inp.inventory, p)),
                inp.inventory,
            );
        }
    }
    // The list.
    let mut rows: Vec<&ChannelDescriptor> = inp
        .inventory
        .iter()
        .filter(|d| st.filter.is_none_or(|f| f == d.channel.entity))
        .filter(|d| matches_query(d, &st.query))
        .collect();
    if rows.is_empty() {
        ui.label(
            RichText::new("No channels match.")
                .small()
                .color(theme::TEXT_3),
        );
        return;
    }
    if !st.by_element {
        let owned: Vec<ChannelDescriptor> = rows.iter().map(|d| (*d).clone()).collect();
        let order: Vec<_> = group_channels_by_quantity(&owned)
            .into_iter()
            .flat_map(|g| g.channels.into_iter().map(|c| c.key.clone()))
            .collect();
        rows.sort_by_key(|d| order.iter().position(|k| k == &d.key).unwrap_or(usize::MAX));
    }
    const LIMIT: usize = 400;
    let total = rows.len();
    egui::ScrollArea::vertical()
        .id_salt("picker-list")
        .min_scrolled_height(300.0)
        .max_height(360.0)
        .show(ui, |ui| {
            for d in rows.iter().take(LIMIT) {
                let on = plot.channels.contains(&d.key);
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                    canvas_glyph::paint(ui.painter(), rect, &glyph_for(inp.config, d));
                    let r = ui.selectable_label(
                        on,
                        RichText::new(format!("{}  {}", d.label, value_text(d))).small(),
                    );
                    if r.clicked() {
                        commit(store, toggle_plot_channel(plot, &d.key), inp.inventory);
                        store.set_selection(selection_for_channel(&d.channel));
                    }
                });
            }
            if total > LIMIT {
                ui.label(
                    RichText::new(format!(
                        "Showing the first {LIMIT} of {total} channels — search to narrow."
                    ))
                    .small()
                    .color(theme::TEXT_3),
                );
            }
        });
    let _ = _add;
}
