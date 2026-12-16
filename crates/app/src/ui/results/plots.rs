//! The plots panel (port of `ResultPlots.tsx`, `PlotChannelPicker.tsx` and the
//! interactive part of `ChannelExplorer.tsx`): plot tabs, the channel picker, the
//! x-axis / path / compare controls, and the stacked charts.

use egui::{Id, RichText, Sense, Ui};
use openflume_core::schema::{NetworkConfig, SolidKind};

use super::ResultsAction;
use super::chart::{self, ChartOutcome, ChartState, CursorInfo, CursorMove};
use crate::state::channel_explorer::{format_channel_value, matches_query};
use crate::state::channels::{
    ChannelDescriptor, ChannelEntity, ResultMode, group_channels_by_quantity, resolve_channel_at,
    selection_for_channel,
};
use crate::state::chart_export::ChartSpec;
use crate::state::chart_math::split_unit;
use crate::state::default_series::{
    DefaultSeries, PROFILE_RULE, ViewChannels, default_series, opening_view, profile_channels,
    result_view_kinds, view_channels,
};
use crate::state::entity_summary::GlyphSpec;
use crate::state::plot_view::{
    ComparableRun, PlotView, PlotViewInputs, available_presets, build_plot_view, preset_keys,
};
use crate::state::plot_view::{SeriesDecor, decorate_view_series};
use crate::state::provenance::{iso_now, provenance_comment_lines, provenance_footer};
use crate::state::result_plots::{
    PLOT_COMPARE_CAP, PlotKind, PlotXAxis, QuantityView, ResultPlot, add_plot_channels as _add,
    derive_plot_name, plot_channels, set_plot_channels, toggle_compare_run, toggle_plot_channel,
    x_axes_for,
};
use crate::state::run_history::RunRecord;
use crate::state::solve::SolveOutput;
use crate::state::store::Store;
use crate::ui::icons::{
    self, Icon, SMALL_BUTTON_SIZE, icon_button, icon_button_small, icon_menu, icon_selectable,
    icon_toggle, relabel,
};
use crate::ui::{canvas_glyph, theme};

/// Below this panel width the channel list folds above the plot.
const NARROW_WIDTH: f32 = 620.0;
/// Width of the channel panel beside the plot.
const PANEL_WIDTH: f32 = 320.0;
/// The channel panel never gets narrower than this beside the plot.
const PANEL_MIN_WIDTH: f32 = 240.0;
/// Height of a row of the channel list.
const ROW_HEIGHT: f32 = 22.0;

pub struct PlotsState {
    pub query: String,
    /// Restrict the picker to one element kind.
    pub filter: Option<ChannelEntity>,
    /// Sort the picker by element rather than quantity.
    pub by_element: bool,
    pub rename: Option<(String, String)>,
    pub charts: std::collections::HashMap<String, ChartState>,
    /// The channel list beside the plot (a toolbar toggle).
    pub panel_open: bool,
    pub cache: RuleCache,
}

impl Default for PlotsState {
    fn default() -> Self {
        PlotsState {
            query: String::new(),
            filter: None,
            by_element: false,
            rename: None,
            charts: std::collections::HashMap::new(),
            panel_open: true,
            cache: RuleCache::default(),
        }
    }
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
    /// Lead the views with a "Table" chip (the steady dock).
    pub table_chip: bool,
}

/// Store an edited copy of the plot on screen.  An edit to the series of a
/// view that follows the rule hands it to the user (`auto` off); a custom
/// plot's name follows its channels until renamed.
fn commit(store: &mut Store, mut plot: ResultPlot, fr: &Frame<'_>) {
    if plot.auto {
        if plot.channels == fr.plot.channels {
            plot.channels.clear();
        } else {
            plot.auto = false;
        }
    }
    if !plot.renamed && plot.kind == PlotKind::Custom {
        let chans = plot_channels(&plot, fr.inp.inventory);
        plot.name = derive_plot_name(plot.x_axis, &chans);
    }
    store.update_result_plot(plot);
}

/// What one frame of the panel works from.
struct Frame<'a> {
    inp: &'a PlotsInput<'a>,
    plot: &'a ResultPlot,
    view: &'a PlotView,
    compar: &'a [ComparableRun<'a>],
    mode: ResultMode,
    time_index: Option<usize>,
    units: &'a crate::state::units::UnitPreferences,
    sig: usize,
    /// The rule in use ("Auto: …"), for a view that follows it.
    rule: Option<&'a str>,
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
    // The result's views exist (and one is active) before anything is drawn.
    st.cache.refresh(inp);
    let kinds = result_view_kinds(inp.result);
    store.ensure_result_views(&kinds);
    let offered = |p: &ResultPlot| p.kind == PlotKind::Custom || kinds.contains(&p.kind);
    let active = store
        .results()
        .active_plot_id
        .as_ref()
        .and_then(|id| store.results().plots.iter().find(|p| &p.id == id))
        .filter(|p| offered(p))
        .cloned();
    let stored = match active {
        Some(p) => p,
        None => {
            let opening = st.cache.opening(inp);
            let id = store
                .result_view_id(opening)
                .or_else(|| store.result_view_id(PlotKind::Profile))
                .expect("the profile view always exists");
            store.set_active_result_plot(&id);
            store
                .results()
                .plots
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .expect("just ensured")
        }
    };
    views_row(ui, store, st, mode, &kinds, inp.table_chip.then_some(false));
    let _ = &stored;
    ui.add_space(theme::SPACE_SM);
    // What the plot draws: the rule's picks while `auto`, then the reference
    // lines (drawn grey and dashed, never counted as series).
    let vc = st.cache.view_channels(&stored, inp);
    let mut plot = stored.clone();
    plot.channels = vc.series.clone();
    let mut drawn_plot = plot.clone();
    drawn_plot.channels.extend(
        vc.references
            .iter()
            .filter(|k| !plot.channels.contains(k))
            .cloned(),
    );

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
    let mut view = build_plot_view(&PlotViewInputs {
        config: inp.config,
        result: inp.result,
        plot: &drawn_plot,
        inventory: inp.inventory,
        time_index,
        units: &units,
        baseline,
        comparable: &compar,
        primary_run_name: inp.primary_run_name,
    });
    decorate_view_series(
        &mut view,
        &SeriesDecor {
            references: &vc.references,
            preview: None,
            element_labels: matches!(plot.kind, PlotKind::Quantity(_)),
            inventory: inp.inventory,
        },
    );
    if plot.kind != PlotKind::Custom && view.empty_message.is_some() {
        view.empty_message = Some(match (&vc.rule, plot.kind) {
            (Some(r), _) => format!("{r}."),
            (None, PlotKind::Quantity(q)) => format!(
                "No {} series on this view: add one with the channel list, or reset it to auto.",
                q.label().to_lowercase()
            ),
            _ => "Nothing to draw on this view.".into(),
        });
    }
    let plot = crate::state::result_plots::coerce_plot_axis(&plot, mode);
    let fr = Frame {
        inp,
        plot: &plot,
        view: &view,
        compar: &compar,
        mode,
        time_index,
        units: &units,
        sig,
        rule: vc.rule.as_deref(),
    };

    let total_w = ui.available_width();
    if total_w < NARROW_WIDTH {
        // Narrow window: the channel list folds above the plot.
        egui::CollapsingHeader::new(
            RichText::new(Icon::List.with(&format!("Channels ({} plotted)", plot.channels.len())))
                .strong(),
        )
        .id_salt("plot-channels-fold")
        .default_open(plot.channels.is_empty())
        .show(ui, |ui| channel_panel(ui, store, st, &fr));
        ui.add_space(theme::SPACE_SM);
        plot_column(ui, store, st, &fr, out);
    } else if st.panel_open {
        let panel_w = (total_w * 0.38).clamp(PANEL_MIN_WIDTH, PANEL_WIDTH);
        let gap = theme::SPACE_LG;
        let plot_w = total_w - panel_w - gap;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                egui::vec2(panel_w, 4000.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        channel_panel(ui, store, st, &fr);
                    });
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(plot_w, 4000.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    plot_column(ui, store, st, &fr, out);
                },
            );
        });
    } else {
        plot_column(ui, store, st, &fr, out);
    }
}

// ── views ───────────────────────────────────────────────────────────────

/// The view chips: the result's quantity views and the profile (fixed, named
/// by their quantity), then the custom views (rename, close), "New custom
/// view" and "Duplicate" (custom only), and the channel-list toggle.  With
/// `table = Some(on)` (the steady dock) a "Table" chip leads the row and a
/// view chip leaves the table.
pub(super) fn views_row(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    mode: ResultMode,
    kinds: &[PlotKind],
    table: Option<bool>,
) {
    let plots: Vec<ResultPlot> = store
        .results()
        .plots
        .iter()
        .filter(|p| p.kind == PlotKind::Custom || kinds.contains(&p.kind))
        .cloned()
        .collect();
    let active_id = store.results().active_plot_id.clone();
    let table_on = table == Some(true);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
        if let Some(on) = table {
            let r = icon_selectable(ui, Icon::Table, on, "Table")
                .on_hover_text("Every node and branch value of the run");
            if r.clicked() {
                store.set_dock_plot(false);
            }
        }
        let n_custom = plots.iter().filter(|p| p.kind == PlotKind::Custom).count();
        for p in &plots {
            let active = !table_on && Some(&p.id) == active_id.as_ref();
            if p.kind != PlotKind::Custom {
                let label = p.kind.label().unwrap_or("View");
                let r = icon_selectable(ui, view_icon(p.kind), active, label).on_hover_text(
                    match p.kind {
                        PlotKind::Profile => {
                            "Pressure (and temperature) along the best flow path".to_string()
                        }
                        _ => format!("{label} against time"),
                    },
                );
                if r.clicked() {
                    store.choose_result_plot(&p.id);
                    store.set_dock_plot(true);
                }
                continue;
            }
            if let Some((id, draft)) = &mut st.rename
                && id == &p.id
            {
                let r = ui.add(
                    egui::TextEdit::singleline(draft)
                        .desired_width(120.0)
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
            let r = icon_selectable(ui, Icon::Chart, active, &p.name)
                .on_hover_text(format!("{} (custom view) — double-click to rename", p.name));
            if r.clicked() {
                store.choose_result_plot(&p.id);
                store.set_dock_plot(true);
            }
            if r.double_clicked() {
                st.rename = Some((p.id.clone(), p.name.clone()));
            }
            if active
                && icon_button_small(ui, Icon::Rename, &format!("Rename {}", p.name)).clicked()
            {
                st.rename = Some((p.id.clone(), p.name.clone()));
            }
            if n_custom > 0
                && icon_button_small(ui, Icon::Close, &format!("Close {}", p.name)).clicked()
            {
                store.remove_result_plot(&p.id);
            }
        }
        if icon_button(ui, Icon::Add, "New custom view: any channels on any axis").clicked() {
            let id = store.add_result_plot(mode);
            store.choose_result_plot(&id);
            store.set_dock_plot(true);
        }
        if !table_on
            && let Some(active) = plots
                .iter()
                .find(|p| Some(&p.id) == active_id.as_ref() && p.kind == PlotKind::Custom)
            && icon_button(
                ui,
                Icon::Duplicate,
                "Duplicate view: a custom copy with the same channels",
            )
            .clicked()
        {
            let id = store.add_result_plot(mode);
            let mut copy = active.clone();
            copy.id = id.clone();
            if copy.renamed {
                copy.name = format!("{} (copy)", copy.name);
            }
            store.update_result_plot(copy);
            store.choose_result_plot(&id);
        }
        if !table_on {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_toggle(
                    ui,
                    Icon::Sidebar,
                    st.panel_open,
                    "Channel list: pick the channels to plot",
                )
                .clicked()
                {
                    st.panel_open = !st.panel_open;
                }
            });
        }
    });
}

fn view_icon(kind: PlotKind) -> Icon {
    use crate::state::result_plots::QuantityView;
    match kind {
        PlotKind::Quantity(QuantityView::Pressure) => Icon::Chart,
        PlotKind::Quantity(QuantityView::Temperature) => Icon::Thermometer,
        PlotKind::Quantity(QuantityView::MassFlow) => Icon::Drop,
        PlotKind::Quantity(QuantityView::Quality) => Icon::Flask,
        PlotKind::Profile => Icon::Ruler,
        PlotKind::Custom => Icon::Chart,
    }
}

/// The rule's picks, the opening view and the profile channels of the
/// displayed result, computed once per result (the rule walks every channel
/// and the flow paths).
#[derive(Default)]
pub struct RuleCache {
    key: (usize, usize),
    series: std::collections::HashMap<QuantityView, DefaultSeries>,
    profile: Option<Vec<String>>,
    opening: Option<PlotKind>,
}

impl RuleCache {
    fn refresh(&mut self, inp: &PlotsInput<'_>) {
        let key = (
            inp.result as *const SolveOutput as usize,
            inp.config as *const NetworkConfig as usize,
        );
        if key != self.key {
            *self = RuleCache {
                key,
                ..RuleCache::default()
            };
        }
    }

    fn series(&mut self, inp: &PlotsInput<'_>, q: QuantityView) -> &DefaultSeries {
        self.series
            .entry(q)
            .or_insert_with(|| default_series(inp.config, inp.result, q))
    }

    fn opening(&mut self, inp: &PlotsInput<'_>) -> PlotKind {
        *self.opening.get_or_insert_with(|| match inp.result {
            SolveOutput::Transient(_) => PlotKind::Quantity(opening_view(inp.config, inp.result)),
            SolveOutput::Steady(_) => PlotKind::Profile,
        })
    }

    fn view_channels(&mut self, plot: &ResultPlot, inp: &PlotsInput<'_>) -> ViewChannels {
        match plot.kind {
            PlotKind::Quantity(q) => {
                let d = self.series(inp, q);
                ViewChannels {
                    series: if plot.auto {
                        d.series_keys()
                    } else {
                        plot.channels.clone()
                    },
                    references: d.reference_keys(),
                    rule: plot.auto.then(|| d.rule.clone()),
                }
            }
            PlotKind::Profile if plot.auto => {
                let series = self
                    .profile
                    .get_or_insert_with(|| profile_channels(inp.config, inp.result))
                    .clone();
                ViewChannels {
                    series,
                    references: Vec::new(),
                    rule: Some(PROFILE_RULE.into()),
                }
            }
            _ => view_channels(plot, inp.config, inp.result),
        }
    }
}

// ── the plot column ─────────────────────────────────────────────────────

fn plot_column(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    fr: &Frame<'_>,
    out: &mut Vec<ResultsAction>,
) {
    let plot = fr.plot;
    let view = fr.view;
    let inp = fr.inp;
    let spec: Option<&ChartSpec> = view.chart.as_ref();
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !fr.compar.is_empty() || inp.baseline.is_some() {
            compare_row(ui, store, fr);
            ui.add_space(theme::SPACE_SM);
        }
        let cs = st.charts.entry(plot.id.clone()).or_default();
        let mut outcome = ChartOutcome::default();
        let config = inp.config;
        let cursor = spec.and_then(|s| cursor_info(s, fr.time_index));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
            if plot.kind == PlotKind::Custom {
                axis_controls(ui, store, fr);
            } else {
                path_control(ui, store, fr);
                match fr.rule {
                    Some(rule) => {
                        ui.label(RichText::new(rule).small().color(theme::TEXT_3))
                            .on_hover_text(
                                "The default-series rule picked these; editing them hands the view to you",
                            );
                    }
                    None => {
                        ui.label(RichText::new("Edited").small().color(theme::TEXT_3));
                        if icons::icon_text_button(ui, Icon::Refresh, "Reset to auto")
                            .on_hover_text("Go back to the series the default rule picks")
                            .clicked()
                        {
                            store.reset_plot_to_auto(&plot.id);
                        }
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
            chart::view_tools(ui, spec, cs);
            chart::tool_gap(ui);
            chart::display_tools(ui, spec, cs);
            chart::tool_gap(ui);
            chart::data_tools(
                ui,
                spec,
                cs,
                cursor.as_ref(),
                &|| provenance_comment_lines(config, &iso_now()),
                &|| provenance_footer(config, &iso_now()),
                inp.model_name,
                &mut outcome,
            );
        });
        ui.add_space(theme::SPACE_SM);
        if let Some(m) = &view.empty_message {
            super::widgets::empty_state(ui, Icon::Chart, m);
        }
        for note in [&view.skipped_note, &view.cap_note, &view.ordinal_note]
            .into_iter()
            .flatten()
        {
            ui.label(RichText::new(note).small().color(theme::TEXT_3));
        }
        if let Some(spec) = spec {
            chart::legend(ui, spec, cs, &mut outcome);
            ui.add_space(theme::SPACE_SM);
            // The transient cursor is the scrubber's sample.
            let cursor_x = spec
                .x_is_time
                .then(|| {
                    let n = spec.x.len();
                    (n > 0).then(|| spec.x[fr.time_index.unwrap_or(n - 1).min(n - 1)])
                })
                .flatten();
            chart::plots(ui, spec, &plot.id, cs, cursor_x, &mut outcome);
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
                let cur = fr.time_index.unwrap_or(n.saturating_sub(1));
                let next = match mv {
                    CursorMove::Left => cur.saturating_sub(1),
                    CursorMove::Right => (cur + 1).min(n.saturating_sub(1)),
                    CursorMove::Home => 0,
                    CursorMove::End => n.saturating_sub(1),
                };
                store.set_time_index(Some(next));
            }
        }
        if let Some(sel) = outcome.locate {
            out.push(ResultsAction::Locate(sel));
        }
        if let Some(text) = outcome.copy {
            ui.ctx().copy_text(text);
        }
        if let Some((name, text, filter, ext)) = outcome.export {
            out.push(ResultsAction::Export {
                name,
                text,
                filter,
                ext,
            });
        }
    });
}

fn cursor_info(spec: &ChartSpec, time_index: Option<usize>) -> Option<CursorInfo> {
    let n = spec.x.len();
    if !spec.x_is_time || n == 0 {
        return None;
    }
    let index = time_index.unwrap_or(n - 1).min(n - 1);
    let (name, unit) = split_unit(&spec.x_label);
    Some(CursorInfo {
        index,
        count: n,
        text: format!(
            "{name} {}{}",
            crate::state::format::format_sig(spec.x[index], 4),
            unit.map(|u| format!(" {u}")).unwrap_or_default()
        ),
    })
}

fn nearest_index(xs: &[f64], x: f64) -> Option<usize> {
    xs.iter()
        .enumerate()
        .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
        .map(|(i, _)| i)
}

fn axis_controls(ui: &mut Ui, store: &mut Store, fr: &Frame<'_>) {
    let (plot, mode) = (fr.plot, fr.mode);
    ui.label(Icon::Axes.text().color(theme::TEXT_3))
        .on_hover_text("X axis: what the plot is drawn against");
    let mut axis = plot.x_axis;
    egui::ComboBox::from_id_salt(("plot-x-axis", &plot.id))
        .selected_text(plot.x_axis.label())
        .show_ui(ui, |ui| {
            for a in x_axes_for(mode) {
                ui.selectable_value(&mut axis, a.id, a.label)
                    .on_hover_text(a.hint);
            }
        })
        .response
        .on_hover_text("X axis: what the plot is drawn against");
    if axis != plot.x_axis {
        commit(
            store,
            ResultPlot {
                x_axis: axis,
                ..plot.clone()
            },
            fr,
        );
    }
    path_control(ui, store, fr);
}

/// The flow path a station axis follows (only when there is a choice).
fn path_control(ui: &mut Ui, store: &mut Store, fr: &Frame<'_>) {
    let (plot, view) = (fr.plot, fr.view);
    if plot.x_axis == PlotXAxis::Station && view.paths.len() > 1 {
        ui.label(Icon::Pipe.text().color(theme::TEXT_3))
            .on_hover_text("Flow path the station axis follows");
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
            })
            .response
            .on_hover_text("Flow path the station axis follows");
        if let Some(id) = chosen {
            commit(
                store,
                ResultPlot {
                    path_id: Some(id),
                    ..plot.clone()
                },
                fr,
            );
        }
    }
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

/// The runs on this plot: the displayed run, the pinned baseline, the compared
/// runs (each removable), and the popover that picks more.
fn compare_row(ui: &mut Ui, store: &mut Store, fr: &Frame<'_>) {
    let (plot, inp, compar, view) = (fr.plot, fr.inp, fr.compar, fr.view);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
        ui.label(RichText::new("Runs").small().color(theme::TEXT_3));
        if let Some(n) = inp.primary_run_name {
            super::widgets::pill(ui, n, theme::ACCENT_HOVER).on_hover_text("The displayed run");
        }
        if let Some(b) = inp.baseline {
            super::widgets::pill(ui, &Icon::Pin.with(&b.name), theme::INFO)
                .on_hover_text("Pinned baseline, overlaid dashed on every plot");
        }
        for id in &plot.compare_run_ids {
            let Some(run) = compar.iter().find(|r| &r.id == id) else {
                continue;
            };
            super::widgets::pill(ui, &run.name, theme::INFO).on_hover_text("Compared run (dashed)");
            if icon_button_small(ui, Icon::Close, &format!("Stop comparing {}", run.name)).clicked()
            {
                commit(store, toggle_compare_run(plot, id), fr);
            }
        }
        if !compar.is_empty() {
            let at_cap = plot.compare_run_ids.len() >= PLOT_COMPARE_CAP;
            icon_menu(
                ui,
                Icon::Compare,
                "Compare runs: overlay another run's values for these channels",
                true,
                |ui| {
                    ui.set_min_width(200.0);
                    ui.label(
                        RichText::new(format!(
                            "OVERLAY RUNS ({}/{PLOT_COMPARE_CAP})",
                            plot.compare_run_ids.len()
                        ))
                        .small()
                        .color(theme::TEXT_3),
                    );
                    for r in compar {
                        let mut on = plot.compare_run_ids.contains(&r.id);
                        let was = on;
                        let enabled = on || !at_cap;
                        let resp = ui
                            .add_enabled(enabled, egui::Checkbox::new(&mut on, &r.name))
                            .on_disabled_hover_text(format!(
                                "At most {PLOT_COMPARE_CAP} runs can be compared on one plot"
                            ));
                        if resp.changed() && on != was {
                            commit(store, toggle_compare_run(plot, &r.id), fr);
                        }
                    }
                },
            );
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

// ── the channel panel ───────────────────────────────────────────────────

/// Colour and dash of the series a channel draws, when it is one (time plots).
fn series_of<'a>(
    spec: Option<&'a ChartSpec>,
    key: &str,
) -> Option<&'a crate::state::chart_export::ChartSeries> {
    spec?
        .groups
        .iter()
        .flat_map(|g| g.series.iter())
        .find(|s| s.id == key)
}

fn channel_panel(ui: &mut Ui, store: &mut Store, st: &mut PlotsState, fr: &Frame<'_>) {
    let (inp, plot) = (fr.inp, fr.plot);
    let value_text = |d: &ChannelDescriptor| -> String {
        match resolve_channel_at(Some(inp.result), &d.channel, fr.time_index) {
            Some(v) => format_channel_value(v, d.quantity, Some(fr.units), fr.sig),
            None => "—".into(),
        }
    };
    let spec = fr.view.chart.as_ref();
    ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);

    // Plotted block.
    let plotted = plot_channels(plot, inp.inventory);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Plotted ({})", plotted.len())).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(!plotted.is_empty(), |ui| {
                if icons::icon_text_button(ui, Icon::Delete, "Clear")
                    .on_hover_text("Remove every channel from this plot")
                    .clicked()
                {
                    commit(store, set_plot_channels(plot, &[]), fr);
                }
            });
        });
    });
    if plotted.is_empty() {
        ui.label(
            RichText::new("Nothing plotted yet. Pick channels below.")
                .small()
                .color(theme::TEXT_3),
        );
    } else {
        egui::ScrollArea::vertical()
            .id_salt("plotted-list")
            .max_height((plotted.len() as f32 * 28.0).min(200.0))
            .auto_shrink([true, true])
            .show(ui, |ui| {
                for d in plotted.iter() {
                    plotted_row(ui, store, st, fr, d, spec, &value_text(d));
                }
            });
    }
    ui.separator();

    // Picker controls.
    ui.add(
        egui::TextEdit::singleline(&mut st.query)
            .hint_text(Icon::Search.with("Search channels…"))
            .desired_width(f32::INFINITY),
    );
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("picker-filter")
            .selected_text(st.filter.map_or("All types", |e| e.group_label()))
            .width(120.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut st.filter, None, "All types");
                for e in crate::state::channels::ENTITY_KINDS {
                    ui.selectable_value(&mut st.filter, Some(e), e.group_label());
                }
            })
            .response
            .on_hover_text("Filter by element type");
        egui::ComboBox::from_id_salt("picker-sort")
            .selected_text(if st.by_element { "Element" } else { "Quantity" })
            .width(90.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut st.by_element, false, "Quantity");
                ui.selectable_value(&mut st.by_element, true, "Element");
            })
            .response
            .on_hover_text("Sort the list by quantity or by element");
    });
    let presets = available_presets(inp.inventory, fr.mode);
    if !presets.is_empty() {
        let mut chosen = None;
        egui::ComboBox::from_id_salt("plot-channel-preset")
            .selected_text("or plot a whole set…")
            .width(ui.available_width() - 8.0)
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
                fr,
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
    let shown = total.min(LIMIT);
    let window_h = ui.ctx().content_rect().height();
    let list_h = (window_h * 0.45).clamp(220.0, 480.0);
    egui::ScrollArea::vertical()
        .id_salt("picker-list")
        .max_height(list_h)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_HEIGHT, shown, |ui, range| {
            for d in &rows[range] {
                list_row(ui, store, fr, d, &value_text(d), plot, inp);
            }
        });
    if total > LIMIT {
        ui.label(
            RichText::new(format!(
                "Showing the first {LIMIT} of {total} channels — search to narrow."
            ))
            .small()
            .color(theme::TEXT_3),
        );
    }
    let _ = _add;
}

/// A plotted channel: series swatch, name, value, show/hide and remove.
fn plotted_row(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    fr: &Frame<'_>,
    d: &ChannelDescriptor,
    spec: Option<&ChartSpec>,
    value: &str,
) {
    let plot = fr.plot;
    let series = series_of(spec, &d.key);
    let hidden = st
        .charts
        .get(&plot.id)
        .is_some_and(|c| c.hidden.contains(&d.key));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let w = ui.available_width();
        match series {
            Some(s) => {
                icons::swatch(ui, chart::color32(&s.color), s.dashed, hidden);
            }
            None => {
                ui.add_space(20.0);
            }
        }
        let label_w = (w - 20.0 - 64.0 - SMALL_BUTTON_SIZE * 2.0 - 4.0 * 4.0 - 2.0).max(60.0);
        ui.allocate_ui_with_layout(
            egui::vec2(label_w, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(egui::vec2(label_w, 18.0));
                ui.add(
                    egui::Label::new(RichText::new(&d.label).small().color(if hidden {
                        theme::TEXT_3
                    } else {
                        theme::TEXT_1
                    }))
                    .truncate(),
                )
                .on_hover_text(&d.label);
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(64.0, 18.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.set_min_size(egui::vec2(64.0, 18.0));
                ui.add(
                    egui::Label::new(RichText::new(value).small().color(theme::TEXT_3)).truncate(),
                );
            },
        );
        if series.is_some() {
            let (icon, tip) = if hidden {
                (Icon::EyeOff, format!("Show {}", d.label))
            } else {
                (Icon::Eye, format!("Hide {}", d.label))
            };
            if icon_button_small(ui, icon, &tip).clicked() {
                let cs = st.charts.entry(plot.id.clone()).or_default();
                if hidden {
                    cs.hidden.remove(&d.key);
                } else {
                    cs.hidden.insert(d.key.clone());
                }
            }
        } else {
            ui.add_space(SMALL_BUTTON_SIZE);
        }
        if icon_button_small(
            ui,
            Icon::Close,
            &format!("Remove {} from this plot", d.label),
        )
        .clicked()
        {
            commit(store, toggle_plot_channel(plot, &d.key), fr);
        }
    });
}

/// One row of the channel list: glyph, name, value; a click adds or removes
/// the channel and selects its element in the model.
fn list_row(
    ui: &mut Ui,
    store: &mut Store,
    fr: &Frame<'_>,
    d: &ChannelDescriptor,
    value: &str,
    plot: &ResultPlot,
    inp: &PlotsInput<'_>,
) {
    let on = plot.channels.contains(&d.key);
    let (rect, r) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let _ = fr;
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if on {
            painter.rect_filled(rect, 4.0, theme::with_alpha(theme::ACCENT, 70));
        } else if r.hovered() {
            painter.rect_filled(rect, 4.0, theme::BG_3);
        }
        let g = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 12.0, rect.center().y),
            egui::vec2(14.0, 14.0),
        );
        canvas_glyph::paint(painter, g, &glyph_for(inp.config, d));
        let font = egui::TextStyle::Small.resolve(ui.style());
        let value_galley = painter.layout_no_wrap(value.to_string(), font.clone(), theme::TEXT_3);
        let value_x = rect.right() - 6.0 - value_galley.size().x;
        painter.galley(
            egui::pos2(value_x, rect.center().y - value_galley.size().y / 2.0),
            value_galley,
            theme::TEXT_3,
        );
        let label_clip = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 24.0, rect.top()),
            egui::pos2(value_x - 6.0, rect.bottom()),
        );
        let label_galley = painter.layout_no_wrap(d.label.clone(), font, theme::TEXT_1);
        painter.with_clip_rect(label_clip).galley(
            egui::pos2(
                label_clip.left(),
                rect.center().y - label_galley.size().y / 2.0,
            ),
            label_galley,
            theme::TEXT_1,
        );
    }
    relabel(&r, egui::WidgetType::SelectableLabel, &d.label, Some(on));
    let r = r.on_hover_text(format!(
        "{} {}: {} — click to {} this plot",
        d.label,
        if on { "(plotted)" } else { "" },
        value,
        if on { "remove from" } else { "add to" }
    ));
    if r.clicked() {
        commit(store, toggle_plot_channel(plot, &d.key), fr);
        store.set_selection(selection_for_channel(&d.channel));
    }
}
