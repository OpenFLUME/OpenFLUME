//! The plots panel: plot tabs, the channel picker, the x-axis / path / compare
//! controls, and the stacked charts.

use egui::{Id, RichText, Sense, Ui};
use openflume_core::schema::{NetworkConfig, SolidKind};

use super::ResultsAction;
use super::chart::{self, ChartOutcome, ChartState, CursorMove};
use crate::state::channel_explorer::{format_channel_value, matches_query};
use crate::state::channel_export::{
    ChannelCsvOptions, ChannelsExportKind, build_channels_csv, channels_export_filename,
};
use crate::state::channels::{
    ChannelDescriptor, ChannelEntity, ResultMode, group_channels_by_quantity, resolve_channel_at,
    selection_for_channel,
};
use crate::state::chart_export::ChartSpec;
use crate::state::default_series::{
    DefaultSeries, ViewChannels, default_series, opening_view, profile_channels,
    profile_quantities, profile_rule, result_view_kinds, view_channels,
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
use crate::ui::icons::{self, Icon, icon_button_small, icon_menu, icon_selectable, relabel};
use crate::ui::{canvas_glyph, theme};

/// Height of a row of the channel list.
const ROW_HEIGHT: f32 = 22.0;

/// The "+ Add" picker's controls.
#[derive(Default)]
pub struct Picker {
    pub query: String,
    /// Restrict the picker to one element kind.
    pub filter: Option<ChannelEntity>,
    /// Sort the picker by element rather than quantity.
    pub by_element: bool,
}

#[derive(Default)]
pub struct PlotsState {
    pub picker: Picker,
    pub rename: Option<(String, String)>,
    pub charts: std::collections::HashMap<String, ChartState>,
    pub cache: RuleCache,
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
        ChannelEntity::Interface => GlyphSpec::Interface {
            kind: config
                .interfaces
                .iter()
                .flatten()
                .find(|i| i.id == id)
                .map(|i| i.kind.as_str().to_string())
                .unwrap_or_default(),
        },
        ChannelEntity::Shaft => GlyphSpec::Shaft,
        ChannelEntity::Tank => GlyphSpec::Tank,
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
    /// The displayed run's config hash, for export provenance.
    pub config_hash: Option<&'a str>,
    /// Fit the charts above this screen y (the dock's bottom) instead of
    /// sizing them from the window.
    pub fit_bottom: Option<f32>,
    /// Drawn in the dock (straight on the tool window) rather than on the
    /// Results tab's page (as a card).
    pub docked: bool,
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
    /// The previewed channel (the canvas selection's), if any.
    preview: Option<&'a str>,
}

/// The series a single canvas selection previews on a time plot: on a
/// quantity view the element's channel of that quantity, on a custom view
/// the element's primary channel.  A profile, a spatial custom view, a
/// steady result or a multi-selection previews nothing.
fn preview_channel(
    plot: &ResultPlot,
    selection: &crate::state::selection::Selection,
    inventory: &[ChannelDescriptor],
    mode: ResultMode,
) -> Option<String> {
    use crate::state::selection::Selection;
    if mode != ResultMode::Transient || plot.x_axis != PlotXAxis::Time {
        return None;
    }
    let (entity, id) = match selection {
        Selection::Node(id) => (ChannelEntity::Node, id.as_str()),
        Selection::Branch(id) => (ChannelEntity::Branch, id.as_str()),
        Selection::SolidNode(id) => (ChannelEntity::SolidNode, id.as_str()),
        Selection::Conductor(id) => (ChannelEntity::Conductor, id.as_str()),
        Selection::Interface(id) => (ChannelEntity::Interface, id.as_str()),
        Selection::Shaft(id) => (ChannelEntity::Shaft, id.as_str()),
        Selection::Tank(id) => (ChannelEntity::Tank, id.as_str()),
        _ => return None,
    };
    match plot.kind {
        PlotKind::Quantity(q) => inventory
            .iter()
            .find(|d| {
                d.channel.entity == entity && d.channel.id == id && d.channel.field == q.field()
            })
            .map(|d| d.key.clone()),
        PlotKind::Custom => {
            crate::state::channels::primary_channel_for_selection(inventory, selection)
                .map(|d| d.key.clone())
        }
        PlotKind::Profile => None,
    }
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
    // What the plot draws: the rule's picks while `auto`, then the constant
    // boundaries (reference lines, never series).
    let vc = st.cache.view_channels(&stored, inp);
    let rule_state = match (&vc.rule, stored.kind) {
        (_, PlotKind::Custom) => RuleState::None,
        (Some(r), _) => RuleState::Auto(r.clone()),
        (None, _) => RuleState::Edited(stored.id.clone()),
    };
    views_row(
        ui,
        store,
        st,
        mode,
        &kinds,
        inp.table_chip.then_some(false),
        &rule_state,
        &profile_quantities(inp.result),
    );
    ui.add_space(theme::SPACE_SM);
    let mut plot = stored.clone();
    plot.channels = vc.series.clone();
    // The canvas selection's series, previewed dashed until kept.
    let preview = preview_channel(&plot, store.selection(), inp.inventory, mode)
        .filter(|k| !plot.channels.contains(k) && !vc.references.contains(k));
    let mut drawn_plot = plot.clone();
    drawn_plot.channels.extend(preview.iter().cloned());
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
    let mut view = build_plot_view(PlotViewInputs {
        config: inp.config,
        result: inp.result,
        plot: &drawn_plot,
        inventory: inp.inventory,
        time_index,
        units: &units,
        baseline,
        comparable: &compar,
        primary_run_name: inp.primary_run_name,
        slots: Some(&mut store.view.series_slots),
        references: &vc.references,
    });
    decorate_view_series(
        &mut view,
        &SeriesDecor {
            preview: preview.as_deref(),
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
        preview: preview.as_deref(),
    };

    plot_column(ui, store, st, &fr, out);
}

// ── views ───────────────────────────────────────────────────────────────

/// Whether the active view follows the default-series rule.
pub(super) enum RuleState {
    /// A custom view, or the table: no rule.
    None,
    /// Following it: the rule's text, behind an ⓘ.
    Auto(String),
    /// The user edited it (the view's id): "Reset to auto".
    Edited(String),
}

/// The view chips, as an editor's tabs: the steady dock's Table, the
/// result's quantity views and the Profile (fixed, named by what they
/// show), then the custom views; the active custom view carries one ⋯
/// (Rename, Duplicate, Close).  An active Profile shows its quantity chips
/// inline.  A transient result ends the row with a labelled "+ New view";
/// a steady one offers custom views from the plot's ⋯ (its happy path is
/// the table and the profile).  The rule's ⓘ, or Reset to auto on an
/// edited view, closes the row.
#[allow(clippy::too_many_arguments)]
pub(super) fn views_row(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    mode: ResultMode,
    kinds: &[PlotKind],
    table: Option<bool>,
    rule: &RuleState,
    profile_quantities: &[QuantityView],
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
        for p in &plots {
            let active = !table_on && Some(&p.id) == active_id.as_ref();
            if p.kind != PlotKind::Custom {
                let label = p.kind.label().unwrap_or("View");
                let r = icon_selectable(ui, view_icon(p.kind), active, label).on_hover_text(
                    match p.kind {
                        PlotKind::Profile => {
                            "Pressure, temperature or mass flow along the main flow path"
                                .to_string()
                        }
                        _ => format!("{label} against time"),
                    },
                );
                if r.clicked() {
                    store.choose_result_plot(&p.id);
                    store.set_dock_plot(true);
                }
                if active && p.kind == PlotKind::Profile && profile_quantities.len() > 1 {
                    let mut q = p.profile_quantity();
                    let options: Vec<(QuantityView, &str, String)> = profile_quantities
                        .iter()
                        .map(|q| {
                            (
                                *q,
                                q.label(),
                                format!("Profile of {}", q.label().to_lowercase()),
                            )
                        })
                        .collect();
                    let labelled: Vec<(QuantityView, &str, &str)> = options
                        .iter()
                        .map(|(v, s, l)| (*v, *s, l.as_str()))
                        .collect();
                    if crate::ui::components::segmented_labelled(ui, &mut q, &labelled)
                        .is_some_and(|r| r.clicked())
                    {
                        store.set_profile_quantity(&p.id, q);
                    }
                }
                continue;
            }
            if let Some((id, draft)) = &mut st.rename
                && id == &p.id
            {
                let r = crate::ui::components::text_edit(
                    ui,
                    egui::TextEdit::singleline(draft).id(Id::unique(("plot-rename", &p.id))),
                    crate::ui::tokens::size::FORM_NUMBER_WIDTH,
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
                .on_hover_text(format!("{} (custom view): double-click to rename", p.name));
            if r.clicked() {
                store.choose_result_plot(&p.id);
                store.set_dock_plot(true);
            }
            if r.double_clicked() {
                st.rename = Some((p.id.clone(), p.name.clone()));
            }
            if active {
                view_menu(ui, store, st, mode, p);
            }
        }
        if mode == ResultMode::Transient
            && icons::icon_text_button(ui, Icon::Add, "New view")
                .on_hover_text("New view: a custom plot of any channels on any axis")
                .clicked()
        {
            new_custom_view(store, mode);
        }
        // The rule sits with the views it chose, not among the series.
        match rule {
            RuleState::Auto(text) if !table_on => {
                let r = icons::icon_button(ui, Icon::Info, text);
                relabel(&r, egui::Role::Label, text, None);
                r.on_hover_text(format!(
                    "{text}.\nConstant boundaries are drawn as labelled reference lines where \
                     they fall inside the plotted range. Adding or removing a series hands \
                     the view to you."
                ));
            }
            RuleState::Edited(id)
                if !table_on
                    && icons::icon_text_button(ui, Icon::Refresh, "Reset to auto")
                        .on_hover_text("Edited: go back to the series the default rule picks")
                        .clicked() =>
            {
                store.reset_plot_to_auto(id);
            }
            _ => {}
        }
    });
}

/// A new custom view, active and shown (a steady one starts on the main
/// path's pressures: `Store::add_result_plot`).
fn new_custom_view(store: &mut Store, mode: ResultMode) {
    let id = store.add_result_plot(mode);
    store.choose_result_plot(&id);
    store.set_dock_plot(true);
}

/// The active custom view's ⋯: Rename, Duplicate, Close.
fn view_menu(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut PlotsState,
    mode: ResultMode,
    p: &ResultPlot,
) {
    let r = icons::icon_menu(
        ui,
        Icon::More,
        "View actions: rename, duplicate or close",
        false,
        |ui| {
            if icons::icon_text_button(ui, Icon::Rename, "Rename")
                .on_hover_text("Rename this view (or double-click its tab)")
                .clicked()
            {
                st.rename = Some((p.id.clone(), p.name.clone()));
                ui.close();
            }
            if icons::icon_text_button(ui, Icon::Duplicate, "Duplicate")
                .on_hover_text("A custom copy with the same channels")
                .clicked()
            {
                let id = store.add_result_plot(mode);
                let mut copy = p.clone();
                copy.id = id.clone();
                if copy.renamed {
                    copy.name = format!("{} (copy)", copy.name);
                }
                store.update_result_plot(copy);
                store.choose_result_plot(&id);
                ui.close();
            }
            ui.separator();
            let close = crate::ui::components::button(
                ui,
                crate::ui::components::ButtonKind::DangerGhost,
                crate::ui::components::ControlSize::Xs,
                Some(Icon::Close),
                "Close view",
            );
            if close.on_hover_text("Close this view").clicked() {
                store.remove_result_plot(&p.id);
                ui.close();
            }
        },
    );
    relabel(
        &r,
        egui::Role::Button,
        &format!("View actions: {}", p.name),
        None,
    );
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
    profile: std::collections::HashMap<(QuantityView, Option<String>), Vec<String>>,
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
                let q = plot.profile_quantity();
                let key = (q, plot.path_id.clone());
                let series = self
                    .profile
                    .entry(key)
                    .or_insert_with(|| {
                        profile_channels(inp.config, inp.result, q, plot.path_id.as_deref())
                    })
                    .clone();
                ViewChannels {
                    series,
                    references: Vec::new(),
                    rule: Some(profile_rule(q)),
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
    // The dock is a tool window: the chart sits on it directly (its height
    // is the chart's); the Results tab's page frames it as a card.
    let card = if inp.docked {
        egui::Frame::new()
    } else {
        theme::card_frame()
    };
    card.show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !plot.compare_run_ids.is_empty() || inp.baseline.is_some() {
            compare_row(ui, store, fr);
            ui.add_space(theme::SPACE_SM);
        }
        let cs = st.charts.entry(plot.id.clone()).or_default();
        let mut outcome = ChartOutcome::default();
        if plot.kind == PlotKind::Custom {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
                axis_controls(ui, store, fr);
            });
        }
        ui.add_space(theme::SPACE_SM);
        if let Some(m) = &view.empty_message {
            // The empty state holds its action: Add series opens the same
            // picker as the legend row's.
            let picker = &mut st.picker;
            super::widgets::empty_state_with(ui, Icon::Chart, m, |ui| {
                add_menu(ui, store, picker, fr, true);
            });
        }
        for note in [&view.skipped_note, &view.cap_note, &view.ordinal_note]
            .into_iter()
            .flatten()
        {
            ui.label(RichText::new(note).small().color(theme::TEXT_3));
        }
        if let Some(spec) = spec {
            let own = &plot.channels;
            let picker = &mut st.picker;
            chart::legend(
                ui,
                spec,
                cs,
                &chart::LegendEdit {
                    removable: &|id: &str| own.iter().any(|k| k == id),
                    preview: fr.preview,
                    cursor: spec
                        .x_is_time
                        .then(|| {
                            let n = spec.x.len();
                            (n > 0).then(|| fr.time_index.unwrap_or(n - 1).min(n - 1))
                        })
                        .flatten(),
                    sig: fr.sig,
                },
                &mut outcome,
                |ui, cs, outcome| tools(ui, store, picker, cs, fr, outcome),
            );
            ui.add_space(theme::SPACE_SM);
            // The transient cursor is the scrubber's sample.
            let cursor_x = spec
                .x_is_time
                .then(|| {
                    let n = spec.x.len();
                    (n > 0).then(|| spec.x[fr.time_index.unwrap_or(n - 1).min(n - 1)])
                })
                .flatten();
            let cap = inp.fit_bottom.map(|bottom| {
                // A stacked plot in the dock gives way to the canvas; on the
                // page it keeps a readable height (the page scrolls).
                let min = if inp.docked {
                    crate::ui::tokens::plot::MIN_HEIGHT
                } else {
                    crate::ui::tokens::plot::PAGE_GROUP_MIN_HEIGHT
                };
                (bottom - ui.cursor().top(), min)
            });
            chart::plots(ui, spec, &plot.id, cs, cursor_x, cap, &mut outcome);
            if let Some(x) = outcome.clicked_x
                && spec.x_is_time
                && let Some(i) = nearest_index(&spec.x, x)
            {
                store.set_time_index(Some(i));
            }
            if let Some(x) = outcome.scrub_x
                && spec.x_is_time
                && let Some(i) = nearest_index(&spec.x, x)
                && Some(i) != fr.time_index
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
        if let Some(key) = outcome.remove.take() {
            commit(store, toggle_plot_channel(plot, &key), fr);
        }
        if let Some(key) = outcome.keep.take() {
            commit(store, _add(plot, &[key]), fr);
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
    crate::ui::components::combo(
        ui,
        egui::ComboBox::from_id_salt(("plot-x-axis", &plot.id)).selected_text(plot.x_axis.label()),
        |ui| {
            for a in x_axes_for(mode) {
                ui.selectable_value(&mut axis, a.id, a.label)
                    .on_hover_text(a.hint);
            }
        },
    )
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

/// The flow path a station axis follows, as a readable label: "Path: LOX
/// source → Exhaust"; a select when the solved flow offers more than one.
fn path_control(ui: &mut Ui, store: &mut Store, fr: &Frame<'_>) {
    let (plot, view) = (fr.plot, fr.view);
    if plot.x_axis != PlotXAxis::Station || view.paths.is_empty() {
        return;
    }
    let tip = "The flow path the profile follows: by default the main one (the most \
               throughput, then the most stations), walked downstream from where mass \
               enters";
    let current = view
        .paths
        .iter()
        .find(|p| Some(&p.id) == view.path_id.as_ref());
    let text = current.map_or("—".to_string(), path_label);
    let mut chosen: Option<String> = None;
    // Right to left in the legend row's tools: the select, then its label.
    let mut select = |ui: &mut Ui| {
        if view.paths.len() == 1 {
            ui.add(
                egui::Label::new(theme::text(
                    &crate::ui::tokens::font::LABEL,
                    &text,
                    crate::ui::tokens::color::TEXT_PRIMARY,
                ))
                .truncate(),
            )
            .on_hover_text(tip);
            return;
        }
        crate::ui::components::combo(
            ui,
            egui::ComboBox::from_id_salt(("plot-path", &plot.id))
                .selected_text(text.clone())
                .width(crate::ui::tokens::size::FORM_CONTROL_WIDTH)
                .truncate(),
            |ui| {
                for p in &view.paths {
                    if ui
                        .selectable_label(Some(&p.id) == view.path_id.as_ref(), path_label(p))
                        .clicked()
                    {
                        chosen = Some(p.id.clone());
                    }
                }
            },
        )
        .response
        .on_hover_text(tip);
    };
    let label = |ui: &mut Ui| {
        ui.label(theme::text(
            &crate::ui::tokens::font::LABEL,
            "Path",
            crate::ui::tokens::color::TEXT_SECONDARY,
        ))
        .on_hover_text(tip);
    };
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        select(ui);
        label(ui);
    } else {
        label(ui);
        select(ui);
    }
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

/// The plot's tools at the right of the legend row (drawn right to left):
/// the ⋯ menu, Fit (while zoomed), Add series, and the profile's path (when
/// there is a choice).
fn tools(
    ui: &mut Ui,
    store: &mut Store,
    picker: &mut Picker,
    cs: &mut ChartState,
    fr: &Frame<'_>,
    outcome: &mut ChartOutcome,
) {
    // Right to left: ⋯ outermost, so it never moves.
    overflow_menu(ui, store, cs, fr, outcome);
    chart::fit_button(ui, cs);
    add_menu(ui, store, picker, fr, false);
    if fr.plot.kind != PlotKind::Custom {
        path_control(ui, store, fr);
    }
}

/// The ⋯ menu: compare runs, the exports (this view and every channel), the
/// plot options.
fn overflow_menu(
    ui: &mut Ui,
    store: &mut Store,
    cs: &mut ChartState,
    fr: &Frame<'_>,
    outcome: &mut ChartOutcome,
) {
    let (plot, inp, compar) = (fr.plot, fr.inp, fr.compar);
    let spec = fr.view.chart.as_ref();
    icon_menu(
        ui,
        Icon::More,
        "More: compare runs, export, plot options",
        true,
        |ui| {
            ui.set_min_width(240.0);
            if fr.mode == ResultMode::Steady {
                if icons::icon_text_button(ui, Icon::Add, "New custom view")
                    .on_hover_text("A free-form plot of any channels on any axis")
                    .clicked()
                {
                    new_custom_view(store, fr.mode);
                    ui.close();
                }
                ui.separator();
            }
            if !compar.is_empty() {
                let at_cap = plot.compare_run_ids.len() >= PLOT_COMPARE_CAP;
                ui.label(
                    RichText::new(format!(
                        "COMPARE RUNS ({}/{PLOT_COMPARE_CAP}, dashed)",
                        plot.compare_run_ids.len()
                    ))
                    .small()
                    .color(theme::TEXT_3),
                );
                for r in compar {
                    let mut on = plot.compare_run_ids.contains(&r.id);
                    let was = on;
                    let enabled = on || !at_cap;
                    let resp =
                        crate::ui::components::checkbox_enabled(ui, &mut on, &r.name, enabled)
                            .on_disabled_hover_text(format!(
                                "At most {PLOT_COMPARE_CAP} runs can be compared on one plot"
                            ));
                    if resp.changed() && on != was {
                        commit(store, toggle_compare_run(plot, &r.id), fr);
                    }
                }
                ui.separator();
            }
            let config = inp.config;
            chart::export_items(
                ui,
                spec,
                cs,
                &|| provenance_comment_lines(config, &iso_now()),
                &|| provenance_footer(config, &iso_now()),
                inp.model_name,
                outcome,
            );
            ui.label(
                RichText::new("EXPORT CHANNELS")
                    .small()
                    .color(theme::TEXT_3),
            );
            let drawn: Vec<ChannelDescriptor> = fr.view.drawn.clone();
            for (label, tip, all) in [
                (
                    "Channels CSV (this view)",
                    "This view's channels with provenance",
                    false,
                ),
                (
                    "Channels CSV (all)",
                    "Every result channel with provenance",
                    true,
                ),
            ] {
                if icons::icon_text_button(ui, Icon::Download, label)
                    .on_hover_text(tip)
                    .clicked()
                {
                    let channels: &[ChannelDescriptor] = if all { inp.inventory } else { &drawn };
                    let csv = build_channels_csv(&ChannelCsvOptions {
                        config,
                        result: Some(inp.result),
                        channels,
                        config_hash: inp.config_hash,
                        generated_at: &iso_now(),
                        units: Some(fr.units),
                    });
                    outcome.export = Some((
                        channels_export_filename(
                            Some(config),
                            channels.len(),
                            if all {
                                ChannelsExportKind::All
                            } else {
                                ChannelsExportKind::View
                            },
                        ),
                        csv,
                        "CSV",
                        "csv",
                    ));
                    ui.close();
                }
            }
            ui.separator();
            chart::options_items(ui, spec, cs);
        },
    );
}

/// The runs on this plot, each with the line it is drawn in: the displayed
/// run solid, the pinned baseline and the compared runs each in its own
/// dash (`plot_view::overlay_pattern`), a compared run with its ×.
fn compare_row(ui: &mut Ui, store: &mut Store, fr: &Frame<'_>) {
    use crate::state::plot_view::overlay_pattern;
    use crate::ui::tokens::{color, font, size, space};
    let (plot, inp, compar, view) = (fr.plot, fr.inp, fr.compar, fr.view);
    let run_key = |ui: &mut Ui, pattern: Option<u8>, name: &str, tip: &str| {
        let (rect, r) = ui.allocate_exact_size(
            egui::vec2(size::ICON + space::S02, size::CONTROL_XS),
            Sense::hover(),
        );
        let sw = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), space::S03));
        chart::swatch_pattern(ui, sw, color::TEXT_SECONDARY, pattern, false);
        r.on_hover_text(tip);
        ui.label(theme::text(&font::LABEL, name, color::TEXT_PRIMARY))
            .on_hover_text(tip);
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
        ui.label(theme::text(&font::LABEL, "Runs", color::TEXT_SECONDARY));
        if let Some(n) = inp.primary_run_name {
            run_key(ui, None, n, "The displayed run: solid lines");
        }
        let mut k = 0;
        if let Some(b) = inp.baseline {
            run_key(
                ui,
                Some(overlay_pattern(k)),
                &Icon::Pin.with(&b.name),
                "The pinned baseline, overlaid on every plot",
            );
            k += 1;
        }
        for id in &plot.compare_run_ids {
            let Some(run) = compar.iter().find(|r| &r.id == id) else {
                continue;
            };
            run_key(
                ui,
                Some(overlay_pattern(k)),
                &run.name,
                "A compared run: its lines take this dash",
            );
            k += 1;
            if icon_button_small(ui, Icon::Close, &format!("Stop comparing {}", run.name)).clicked()
            {
                commit(store, toggle_compare_run(plot, id), fr);
            }
        }
        if !view.empty_overlays.is_empty() {
            ui.label(theme::text(
                &font::LABEL,
                format!(
                    "{} has nothing to draw on this axis.",
                    view.empty_overlays.join(", ")
                ),
                color::SUPPORT_WARNING,
            ));
        }
    });
}

// ── the channel panel ───────────────────────────────────────────────────

/// "+ Add": the channel picker (search, element filter, sort, whole sets and
/// the list) as a popover on the legend row.  A row adds or removes its
/// channel, and on an auto view that hands the view to the user.
fn add_menu(ui: &mut Ui, store: &mut Store, pk: &mut Picker, fr: &Frame<'_>, primary: bool) {
    // The toolbar's ghost action, like the row's other controls; the empty
    // state's one main action.
    let r = if primary {
        crate::ui::icons::icon_text_button_kind(
            ui,
            crate::ui::components::ButtonKind::Primary,
            Icon::Add,
            "Add series",
        )
    } else {
        crate::ui::icons::icon_text_button(ui, Icon::Add, "Add")
    };
    relabel(&r, egui::Role::Button, "Add series", None);
    let r = r.on_hover_text("Add series: search every result channel");
    egui::Popup::menu(&r)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(340.0)
        .show(|ui| {
            ui.set_min_width(320.0);
            picker(ui, store, pk, fr);
        });
}

fn picker(ui: &mut Ui, store: &mut Store, st: &mut Picker, fr: &Frame<'_>) {
    let (inp, plot) = (fr.inp, fr.plot);
    let value_text = |d: &ChannelDescriptor| -> String {
        match resolve_channel_at(Some(inp.result), &d.channel, fr.time_index) {
            Some(v) => format_channel_value(v, d.quantity, Some(fr.units), fr.sig),
            None => "—".into(),
        }
    };
    ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_SM, theme::SPACE_SM);
    let plotted = plot_channels(plot, inp.inventory);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Shown ({})", plotted.len())).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(!plotted.is_empty(), |ui| {
                if icons::icon_text_button(ui, Icon::Delete, "Clear")
                    .on_hover_text("Remove every series from this view")
                    .clicked()
                {
                    commit(store, set_plot_channels(plot, &[]), fr);
                }
            });
        });
    });
    // Picker controls.
    crate::ui::components::text_edit(
        ui,
        egui::TextEdit::singleline(&mut st.query).hint_text(Icon::Search.with("Search channels…")),
        f32::INFINITY,
    );
    ui.horizontal(|ui| {
        crate::ui::components::combo(
            ui,
            egui::ComboBox::from_id_salt("picker-filter")
                .selected_text(st.filter.map_or("All types", |e| e.group_label()))
                .width(120.0),
            |ui| {
                ui.selectable_value(&mut st.filter, None, "All types");
                for e in crate::state::channels::ENTITY_KINDS {
                    ui.selectable_value(&mut st.filter, Some(e), e.group_label());
                }
            },
        )
        .response
        .on_hover_text("Filter by element type");
        crate::ui::components::combo(
            ui,
            egui::ComboBox::from_id_salt("picker-sort")
                .selected_text(if st.by_element { "Element" } else { "Quantity" })
                .width(90.0),
            |ui| {
                ui.selectable_value(&mut st.by_element, false, "Quantity");
                ui.selectable_value(&mut st.by_element, true, "Element");
            },
        )
        .response
        .on_hover_text("Sort the list by quantity or by element");
    });
    let presets = available_presets(inp.inventory, fr.mode);
    if !presets.is_empty() {
        let mut chosen = None;
        crate::ui::components::combo(
            ui,
            egui::ComboBox::from_id_salt("plot-channel-preset")
                .selected_text("or plot a whole set…")
                .width(ui.available_width() - 8.0),
            |ui| {
                for p in &presets {
                    if ui.selectable_label(false, p.label).clicked() {
                        chosen = Some(*p);
                    }
                }
            },
        );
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
    relabel(&r, egui::Role::Button, &d.label, Some(on));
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
