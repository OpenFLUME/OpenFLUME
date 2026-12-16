//! The interactive chart (the `egui_plot` replacement of `InteractiveChart.tsx`).
//!
//! Three pieces, drawn in this order by the plots panel:
//!
//! * the toolbar is gestures plus [`fit_button`] (only while zoomed) and the
//!   ⋯ menu the plots panel builds from [`options_items`] (log scale,
//!   markers, grid, legend, show / hide all, line width, height) and
//!   [`export_items`] (copy, CSV, SVG dark and light).
//! * [`legend`]: one chip per series (colour swatch, name, × or Keep);
//!   a click shows or hides the series, hovering one highlights its line.
//! * [`plots`]: one plot per quantity, stacked, with the x axis (and its zoom)
//!   linked between them.
//!
//! Gestures: a primary drag zooms into a box (as the TypeScript chart did),
//! Shift + drag pans, Ctrl + scroll or pinch zooms, a double-click (or Fit)
//! returns to the full range, and a drag that starts on the time cursor
//! scrubs it.  The hover readout is always on: a vertical rule at the nearest
//! sample in every stacked plot, a marker on each visible series and a
//! readout (value and unit) of that sample.  A click sets the cursor (the time
//! index on a transient plot), and ←/→/Home/End move it while the chart is
//! hovered.

use std::collections::HashSet;

use egui::{Color32, Id, PointerButton, RichText, Sense, Ui, Vec2, Vec2b};
use egui_plot::{AxisHints, Line, LineStyle, Plot, PlotPoint, PlotPoints, Points, VLine};

use crate::state::chart_export::{
    ChartGroup, ChartSeries, ChartSpec, SvgView, chart_csv, chart_svg_view, finite_range,
};
use crate::state::chart_math::{
    default_plot_height, hex_rgb, log_scale_allowed, log10_values, split_unit, tick_text,
};
use crate::state::ids::safe_filename;
use crate::state::selection::Selection;
use crate::ui::components as c;
use crate::ui::icons::{self, Icon, icon_text_button, relabel};
use crate::ui::theme;
use crate::ui::tokens::{color, font, plot as plot_tokens, radius, size, space, stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorMove {
    Left,
    Right,
    Home,
    End,
}

#[derive(Debug, Default)]
pub struct ChartOutcome {
    /// A click at this x (display units).
    pub clicked_x: Option<f64>,
    pub cursor_move: Option<CursorMove>,
    pub locate: Option<Selection>,
    /// `(file name, text, filter, ext)` to hand to the platform.
    pub export: Option<(String, String, &'static str, &'static str)>,
    /// Text for the clipboard (the visible series as CSV).
    pub copy: Option<String>,
    /// A legend chip's × : remove this series (channel key) from the view.
    pub remove: Option<String>,
    /// The preview chip's Keep: pin this series (channel key) to the view.
    pub keep: Option<String>,
    /// The time cursor was dragged to this x (display units).
    pub scrub_x: Option<f64>,
}

/// What the legend may do beyond show / hide, and where it reads values.
pub struct LegendEdit<'a> {
    /// Series with a × (the view's own series; not overlays).
    pub removable: &'a dyn Fn(&str) -> bool,
    /// The previewed series, which gets Keep instead of ×.
    pub preview: Option<&'a str>,
    /// The sample the values are read at while nothing is hovered (the time
    /// cursor's); `None` shows values only while the pointer is on the plot.
    pub cursor: Option<usize>,
    /// Display precision (significant figures).
    pub sig: usize,
}

/// Per-plot chart state (session only).
#[derive(Debug, Clone)]
pub struct ChartState {
    pub hidden: HashSet<String>,
    /// Hover readout, nearest-sample rule and markers on the pointer (always
    /// on; kept as state for the hover logic).
    pub crosshair: bool,
    /// The user zoomed or panned since the last fit ("Fit" is offered).
    pub zoomed: bool,
    /// Logarithmic y axes (only where the data is positive).
    pub log_y: bool,
    pub grid: bool,
    /// Constant boundaries as labelled reference lines (where they fall
    /// inside the plotted range).
    pub references: bool,
    pub legend: bool,
    /// Sample markers; `None` follows the axis (on for station / position plots,
    /// where a series is a handful of points, off for time histories).
    pub markers: Option<bool>,
    pub line_width: f32,
    /// Height of one stacked chart; `None` sizes it from the window.
    pub height: Option<f32>,
    /// Bumping the nonce gives the plots fresh ids, i.e. resets zoom.
    pub reset_nonce: u64,
    pending_zoom: Option<f32>,
    /// The sample x under the pointer in the previous frame (drawn in every
    /// stacked plot, so the rule runs through all of them).
    hover_x: Option<f64>,
    /// The series whose legend chip is hovered (its line is highlighted).
    hovered_series: Option<String>,
    /// The time cursor's x (display units) as last drawn, and its screen x
    /// per stacked plot, so a press on it starts a scrub.
    pub cursor_x: Option<f64>,
    cursor_screen: Vec<(egui::Rect, f32)>,
    /// The data area of each stacked plot as last drawn (layout tests).
    plot_rects: Vec<egui::Rect>,
    /// Each stacked plot's bounds as last drawn: `(min, max)` in plot units.
    plot_bounds: Vec<([f64; 2], [f64; 2])>,
    /// The x ticks (labels and grid lines) of the last stacked plot, in
    /// screen x, as last drawn.
    x_ticks: Vec<f32>,
    /// The y ticks of the first plot, in display units, as last drawn.
    y_ticks: Vec<f64>,
    /// Whether the time cursor was inside the (possibly zoomed) view.
    cursor_visible: bool,
    /// Each stacked plot's y axis title, as last drawn.
    y_titles: Vec<String>,
    /// A drag that started on the time cursor is scrubbing.
    scrubbing: bool,
    /// The series as last drawn (tests).
    drawn: Vec<DrawnSeries>,
    /// The boundary references as last drawn: (label, its line was drawn).
    drawn_references: Vec<(String, bool)>,
    /// The legend as last drawn.
    legend_items: Vec<LegendItem>,
    /// The station names drawn along the top of a profile.
    drawn_names: Vec<String>,
}

/// A series as the chart last drew it (a test hook).
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnSeries {
    pub id: String,
    pub label: String,
    /// `#rrggbb`.
    pub color: String,
    pub dashed: bool,
    /// The dash pattern of a dashed line.
    pub pattern: u8,
}

impl Default for ChartState {
    fn default() -> Self {
        ChartState {
            hidden: HashSet::new(),
            crosshair: true,
            zoomed: false,
            log_y: false,
            grid: true,
            references: true,
            legend: true,
            markers: None,
            line_width: 1.8,
            height: None,
            reset_nonce: 0,
            pending_zoom: None,
            hover_x: None,
            hovered_series: None,
            cursor_x: None,
            cursor_screen: Vec::new(),
            plot_rects: Vec::new(),
            plot_bounds: Vec::new(),
            x_ticks: Vec::new(),
            y_ticks: Vec::new(),
            cursor_visible: false,
            y_titles: Vec::new(),
            scrubbing: false,
            drawn: Vec::new(),
            drawn_references: Vec::new(),
            legend_items: Vec::new(),
            drawn_names: Vec::new(),
        }
    }
}

impl ChartState {
    /// The data area of each stacked plot, as last drawn.
    pub fn plot_rects(&self) -> &[egui::Rect] {
        &self.plot_rects
    }

    /// The series as last drawn, every stacked plot in order.
    pub fn drawn_series(&self) -> &[DrawnSeries] {
        &self.drawn
    }

    /// Each drawn series' dash pattern (`None`: solid).
    pub fn drawn_patterns(&self) -> Vec<Option<u8>> {
        self.drawn
            .iter()
            .map(|s| s.dashed.then_some(s.pattern))
            .collect()
    }

    /// The boundary references as last drawn: each one's label, and
    /// whether its line was drawn (it lies inside the plotted range).
    pub fn drawn_references(&self) -> &[(String, bool)] {
        &self.drawn_references
    }

    /// Whether `id` is drawn: a series not hidden, a reference while the
    /// references are on.
    fn shows(&self, spec: &ChartSpec, id: &str) -> bool {
        if spec
            .groups
            .iter()
            .any(|g| g.references.iter().any(|r| r.id == id))
        {
            return self.references && !self.hidden.contains(id);
        }
        !self.hidden.contains(id)
    }

    /// The station names drawn along the top of a profile, as last drawn.
    pub fn drawn_names(&self) -> &[String] {
        &self.drawn_names
    }

    /// The legend as last drawn: each item's name, value and state.
    pub fn legend_items(&self) -> &[LegendItem] {
        &self.legend_items
    }

    /// Each stacked plot's bounds as last drawn, `(min, max)`: x, then y
    /// (log10 on a log axis).
    pub fn plot_bounds(&self) -> &[([f64; 2], [f64; 2])] {
        &self.plot_bounds
    }

    /// The y ticks of the first plot (each a label and a grid line), in
    /// display units, as last drawn.
    pub fn y_ticks(&self) -> &[f64] {
        &self.y_ticks
    }

    /// What an SVG export shows: the zoomed x range, the log scale.
    pub fn svg_view(&self) -> SvgView {
        SvgView {
            x_range: self
                .zoomed
                .then(|| self.plot_bounds.first().map(|(lo, hi)| (lo[0], hi[0])))
                .flatten(),
            log_y: self.log_y,
        }
    }

    /// Each stacked plot's y axis title, as last drawn.
    pub fn y_titles(&self) -> &[String] {
        &self.y_titles
    }

    /// Whether the time cursor was drawn: inside the (zoomed) view.
    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    /// The x ticks of the bottom plot (each a label and a grid line), in
    /// screen x, as last drawn.
    pub fn x_ticks(&self) -> &[f32] {
        &self.x_ticks
    }

    /// The time cursor's screen x in each stacked plot, as last drawn.
    pub fn cursor_screen_x(&self) -> Vec<f32> {
        self.cursor_screen.iter().map(|(_, x)| *x).collect()
    }

    /// Request a zoom of the x range about its centre (`> 1` zooms in), applied
    /// on the next frame.
    pub fn zoom(&mut self, factor: f32) {
        self.pending_zoom = Some(factor);
    }

    fn markers_on(&self, spec: &ChartSpec) -> bool {
        self.markers.unwrap_or(!spec.x_is_time)
    }
}

pub fn color32(hex: &str) -> Color32 {
    crate::ui::tokens::colormap::from_rgb(hex_rgb(hex))
}

/// Line pieces of a series: contiguous finite runs (a NaN breaks the line);
/// stairs hold each value until the next sample.
fn pieces(xs: &[f64], ys: &[f64], step: bool) -> Vec<Vec<[f64; 2]>> {
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut cur: Vec<[f64; 2]> = Vec::new();
    for (&x, &y) in xs.iter().zip(ys) {
        if !x.is_finite() || !y.is_finite() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if step && let Some(prev) = cur.last().copied() {
            cur.push([x, prev[1]]);
        }
        cur.push([x, y]);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn nearest(xs: &[f64], x: f64) -> Option<usize> {
    if xs.is_empty() {
        return None;
    }
    let i = xs.partition_point(|v| *v < x);
    Some(match i {
        0 => 0,
        n if n >= xs.len() => xs.len() - 1,
        n => {
            if (x - xs[n - 1]).abs() <= (xs[n] - x).abs() {
                n - 1
            } else {
                n
            }
        }
    })
}

fn fmt(v: f64) -> String {
    crate::state::format::format_sig(v, 4)
}

fn series_values(g: &ChartGroup) -> impl Iterator<Item = &[f64]> {
    g.series.iter().map(|s| s.values.as_slice())
}

fn group_log_ok(g: &ChartGroup) -> bool {
    log_scale_allowed(series_values(g))
}

fn all_ids(spec: &ChartSpec) -> HashSet<String> {
    spec.groups
        .iter()
        .flat_map(|g| g.series.iter().map(|s| s.id.clone()))
        .collect()
}

// ── toolbar ─────────────────────────────────────────────────────────────

/// "Fit": back to the full range.  Shown only while the plot is zoomed or
/// panned (a double-click does the same).
pub fn fit_button(ui: &mut Ui, st: &mut ChartState) {
    if st.zoomed
        && icon_text_button(ui, Icon::Fit, "Fit")
            .on_hover_text("Fit: back to the full range (or double-click the plot)")
            .clicked()
    {
        st.reset_nonce += 1;
        st.zoomed = false;
    }
}

/// The plot options of the ⋯ menu: log scale, sample markers, grid, legend,
/// show / hide all, line width and height.
pub fn options_items(ui: &mut Ui, spec: Option<&ChartSpec>, st: &mut ChartState) {
    ui.label(theme::text(
        &font::LABEL,
        "Plot options",
        color::TEXT_HELPER,
    ));
    let log_ok = spec.is_some_and(|s| s.groups.iter().any(group_log_ok));
    let mut log_on = st.log_y && log_ok;
    let r = crate::ui::components::checkbox_enabled(ui, &mut log_on, "Log scale", log_ok)
        .on_disabled_hover_text("Log scale needs a quantity that stays positive");
    if r.changed() {
        st.log_y = log_on;
    }
    if let Some(s) = spec {
        let mut markers = st.markers_on(s);
        if crate::ui::components::checkbox(ui, &mut markers, "Sample markers").changed() {
            st.markers = Some(markers);
        }
    }
    crate::ui::components::checkbox(ui, &mut st.grid, "Grid lines");
    if spec.is_some_and(|s| s.groups.iter().any(|g| !g.references.is_empty())) {
        crate::ui::components::checkbox(ui, &mut st.references, "Boundary values").on_hover_text(
            "Constant boundaries (a reservoir, the ambient) as labelled reference lines, \
                 where they fall inside the plotted range",
        );
    }
    crate::ui::components::checkbox(ui, &mut st.legend, "Legend");
    ui.horizontal(|ui| {
        if ui.button("Show all").clicked() {
            st.hidden.clear();
        }
        if ui.button("Hide all").clicked()
            && let Some(s) = spec
        {
            st.hidden = all_ids(s);
        }
    });
    ui.add(egui::Slider::new(&mut st.line_width, 1.0..=4.0).text("Line width"));
    let mut auto = st.height.is_none();
    if crate::ui::components::checkbox(ui, &mut auto, "Automatic height").changed() {
        st.height = if auto { None } else { Some(240.0) };
    }
    if let Some(h) = &mut st.height {
        ui.add(egui::Slider::new(h, 120.0..=520.0).text("Height (px)"));
    }
    if icon_text_button(ui, Icon::Refresh, "Restore defaults").clicked() {
        let hidden = std::mem::take(&mut st.hidden);
        let nonce = st.reset_nonce + 1;
        *st = ChartState {
            hidden,
            reset_nonce: nonce,
            ..ChartState::default()
        };
    }
}

/// The chart exports of the ⋯ menu: copy CSV, CSV, SVG dark and light.
pub fn export_items(
    ui: &mut Ui,
    spec: Option<&ChartSpec>,
    st: &ChartState,
    provenance: &dyn Fn() -> Vec<String>,
    footer: &dyn Fn() -> String,
    file_stem: &str,
    out: &mut ChartOutcome,
) {
    let Some(s) = spec else { return };
    ui.label(theme::text(
        &font::LABEL,
        "Export this view",
        color::TEXT_HELPER,
    ));
    let stem = format!("{}-{}", safe_filename(file_stem), safe_filename(&s.title));
    if icon_text_button(ui, Icon::Copy, "Copy CSV")
        .on_hover_text("The visible series to the clipboard")
        .clicked()
    {
        out.copy = Some(chart_csv(s, &|id| !st.shows(s, id), &provenance()));
        ui.close();
    }
    if icon_text_button(ui, Icon::Csv, "CSV")
        .on_hover_text("The visible series (display units, provenance header)")
        .clicked()
    {
        let text = chart_csv(s, &|id| !st.shows(s, id), &provenance());
        out.export = Some((format!("{stem}.csv"), text, "CSV", "csv"));
        ui.close();
    }
    if icon_text_button(ui, Icon::Svg, "SVG")
        .on_hover_text("The view as shown (zoom, log scale), with legend and provenance footer")
        .clicked()
    {
        let text = chart_svg_view(s, &|id| !st.shows(s, id), &footer(), true, &st.svg_view());
        out.export = Some((format!("{stem}.svg"), text, "SVG image", "svg"));
        ui.close();
    }
    if icon_text_button(ui, Icon::Svg, "SVG (light)")
        .on_hover_text("Light background, for reports")
        .clicked()
    {
        let text = chart_svg_view(s, &|id| !st.shows(s, id), &footer(), false, &st.svg_view());
        out.export = Some((format!("{stem}-light.svg"), text, "SVG image", "svg"));
        ui.close();
    }
}

// ── legend ──────────────────────────────────────────────────────────────

/// One legend item as last drawn (a test hook).
#[derive(Debug, Clone, PartialEq)]
pub struct LegendItem {
    pub id: String,
    pub label: String,
    /// The value shown with its unit ("" when there is none to show).
    pub value: String,
    pub hidden: bool,
    /// In the "+N more" list rather than the row.
    pub overflowed: bool,
}

/// What one item shows.
struct Item<'a> {
    s: &'a ChartSeries,
    name: String,
    value: String,
    /// Room kept for the value, so the row does not shift while scrubbing.
    value_w: f32,
    preview: bool,
    /// A preview squeezed by a narrow row: no "Preview:" prefix, Keep as
    /// an icon (the italic name and the white dash still say it).
    compact: bool,
}

fn value_text(v: Option<f64>, unit: Option<&str>, sig: usize) -> String {
    match v {
        Some(v) if v.is_finite() => format!(
            "{}{}",
            crate::state::format::format_sig(v, sig),
            unit.map(|u| format!(" {u}")).unwrap_or_default()
        ),
        Some(_) => "—".into(),
        None => String::new(),
    }
}

/// The legend: one row, the read-out x on the left ("t = 42 s": the time
/// cursor, or the hovered sample), then one item per series (swatch, name,
/// value at that x with its unit), "+N more" for what does not fit, the
/// preview last (italic, with Keep); `tools` (Add series, Fit, ⋯) on the
/// right.  A click hides or shows a series, Alt-click shows only it (again:
/// all), hovering an item highlights its line and shows its ×.
pub fn legend(
    ui: &mut Ui,
    spec: &ChartSpec,
    st: &mut ChartState,
    edit: &LegendEdit<'_>,
    out: &mut ChartOutcome,
    tools: impl FnOnce(&mut Ui, &mut ChartState, &mut ChartOutcome),
) {
    st.hovered_series = None;
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), size::CONTROL_XS),
        Sense::hover(),
    );
    // The tools first, right-aligned, so they never move as items come and
    // go (an open ⋯ menu keeps its id).
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("legend-tools")
            .max_rect(row)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.spacing_mut().item_spacing = egui::vec2(space::S02, space::S02);
    tools(&mut right, st, out);
    let tools_left = right.min_rect().left().min(row.right());
    st.legend_items.clear();
    if !st.legend {
        return;
    }
    let left = egui::Rect::from_min_max(
        row.min,
        egui::pos2((tools_left - space::S03).max(row.left()), row.bottom()),
    );
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("legend-items")
            .max_rect(left)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    ui.set_clip_rect(left.intersect(ui.clip_rect()));
    ui.spacing_mut().item_spacing = egui::vec2(space::S03, space::S02);

    // Where the values are read: the hovered sample, else the cursor's.
    let hovered = st.hover_x.and_then(|x| nearest(&spec.x, x));
    let at = hovered.or(edit.cursor);
    let (x_name, x_unit) = split_unit(&spec.x_label);
    if let Some(i) = at
        && let Some(x) = spec.x.get(i)
    {
        let name = if spec.x_is_time { "t =" } else { x_name };
        let text = format!(
            "{name} {}{}",
            fmt(*x),
            x_unit.map(|u| format!(" {u}")).unwrap_or_default()
        );
        let c = if hovered.is_some() {
            color::TEXT_PRIMARY
        } else {
            color::TEXT_SECONDARY
        };
        ui.label(theme::text(&font::LABEL, &text, c))
            .on_hover_text(if hovered.is_some() {
                "The values at the sample under the pointer"
            } else {
                "The values at the time cursor"
            });
    }

    let sig = edit.sig;
    let all: Vec<String> = spec
        .groups
        .iter()
        .flat_map(|g| g.series.iter().map(|s| s.id.clone()))
        .collect();
    let mut items: Vec<Item> = Vec::new();
    for g in &spec.groups {
        let (_, unit) = split_unit(&g.y_label);
        for s in &g.series {
            let v = at.map(|i| s.values.get(i).copied().unwrap_or(f64::NAN));
            let value = value_text(v, unit, sig);
            // The widest value the series can show at this precision.
            let n = s.values.len();
            let stride = (n / 24).max(1);
            let value_w = if at.is_some() {
                s.values
                    .iter()
                    .step_by(stride)
                    .chain(s.values.last())
                    .map(|v| value_text(Some(*v), unit, sig))
                    .chain(std::iter::once(value.clone()))
                    .map(|t| text_w(&ui, &t))
                    .fold(0.0_f32, f32::max)
            } else {
                0.0
            };
            let preview = edit.preview == Some(s.id.as_str());
            items.push(Item {
                s,
                name: if preview {
                    format!("Preview: {}", s.label.trim_end_matches(" (preview)"))
                } else {
                    s.label.clone()
                },
                value,
                value_w,
                preview,
                compact: false,
            });
        }
    }
    let width_of = |ui: &Ui, it: &Item| {
        let keep = match (it.preview, it.compact) {
            (false, _) => 0.0,
            (true, false) => space::S03 + text_w(ui, "Keep") + size::ICON + space::S05,
            (true, true) => space::S03 + size::CONTROL_XS,
        };
        item_w(ui, &it.name, it.value_w) + keep
    };
    // On a narrow row the preview gives up its prefix and Keep's text
    // before the series give up their places.
    let row_w = ui.available_width();
    let needed: f32 = items.iter().map(|it| width_of(&ui, it) + space::S03).sum();
    if needed > row_w
        && let Some(it) = items.iter_mut().find(|it| it.preview)
    {
        it.compact = true;
        it.name = it.s.label.trim_end_matches(" (preview)").to_string();
    }
    // The preview always shows; the others fill the row in order, the rest
    // go to "+N more".
    let gap = space::S03;
    let mut avail = ui.available_width();
    let preview_w = items
        .iter()
        .find(|it| it.preview)
        .map_or(0.0, |it| width_of(&ui, it) + gap);
    avail -= preview_w;
    let others: Vec<usize> = (0..items.len()).filter(|i| !items[*i].preview).collect();
    let total: f32 = others.iter().map(|i| width_of(&ui, &items[*i]) + gap).sum();
    let mut shown: Vec<usize> = others.clone();
    if total > avail {
        let more_w = text_w(&ui, "+99 more") + 2.0 * space::S03 + gap;
        let mut used = 0.0;
        shown = others
            .iter()
            .copied()
            .take_while(|i| {
                used += width_of(&ui, &items[*i]) + gap;
                used <= avail - more_w
            })
            .collect();
    }
    let overflow: Vec<usize> = others
        .iter()
        .copied()
        .filter(|i| !shown.contains(i))
        .collect();
    for &i in &shown {
        legend_item(&mut ui, st, &items[i], edit, out, false, &all);
    }
    if !overflow.is_empty() {
        let label = format!("+{} more", overflow.len());
        let r = c::button(
            &mut ui,
            c::ButtonKind::Ghost,
            c::ControlSize::Xs,
            None,
            &label,
        )
        .on_hover_text("The series that do not fit on this row");
        egui::Popup::menu(&r)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(space::S03, space::S01);
                for &i in &overflow {
                    ui.horizontal(|ui| legend_item(ui, st, &items[i], edit, out, true, &all));
                }
            });
    }
    if let Some(it) = items.iter().find(|it| it.preview) {
        legend_item(&mut ui, st, it, edit, out, false, &all);
    }
    // Overflowed items are only drawn while their list is open; record them.
    for &i in &overflow {
        if !st.legend_items.iter().any(|l| l.id == items[i].s.id) {
            st.legend_items.push(LegendItem {
                id: items[i].s.id.clone(),
                label: items[i].name.clone(),
                value: items[i].value.clone(),
                hidden: st.hidden.contains(&items[i].s.id),
                overflowed: true,
            });
        }
    }
}

fn text_w(ui: &Ui, t: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(t.to_string(), font::LABEL.font_id(), color::TEXT_PRIMARY)
        .size()
        .x
}

/// An item's width: padding, swatch, name, value cell.
fn item_w(ui: &Ui, name: &str, value_w: f32) -> f32 {
    let value = if value_w > 0.0 {
        space::S02 + value_w
    } else {
        0.0
    };
    2.0 * space::S02 + SWATCH_W + space::S02 + text_w(ui, name) + value
}

const SWATCH_W: f32 = size::INDICATOR;

fn legend_item(
    ui: &mut Ui,
    st: &mut ChartState,
    it: &Item<'_>,
    edit: &LegendEdit<'_>,
    out: &mut ChartOutcome,
    in_list: bool,
    all: &[String],
) {
    let s = it.s;
    let hidden = st.hidden.contains(&s.id);
    let text_color = if hidden {
        color::TEXT_DISABLED
    } else {
        color::TEXT_SECONDARY
    };
    let name_style = if it.preview {
        theme::text(&font::LABEL, &it.name, text_color).italics()
    } else {
        theme::text(&font::LABEL, &it.name, text_color)
    };
    let name = egui::WidgetText::from(name_style).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let w = item_w(ui, &it.name, it.value_w);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(w, size::CONTROL_XS), Sense::click());
    let removable = !it.preview && (edit.removable)(&s.id);
    let hot = ui.rect_contains_pointer(rect);
    if hot {
        st.hovered_series = Some(s.id.clone());
        ui.painter()
            .rect_filled(rect, radius::CONTROL, color::BACKGROUND_HOVER);
    }
    let pad = space::S02;
    let sw = egui::Rect::from_min_size(
        egui::pos2(rect.left() + pad, rect.center().y - space::S03 / 2.0),
        egui::vec2(SWATCH_W, space::S03),
    );
    swatch_pattern(
        ui,
        sw,
        color32(&s.color),
        s.dashed.then_some(s.pattern),
        hidden,
    );
    let name_pos = egui::pos2(
        sw.right() + space::S02,
        rect.center().y - name.size().y / 2.0,
    );
    let name_w = name.size().x;
    ui.painter().galley(name_pos, name, text_color);
    if hidden {
        ui.painter().line_segment(
            [
                egui::pos2(name_pos.x, rect.center().y),
                egui::pos2(name_pos.x + name_w, rect.center().y),
            ],
            stroke::border(color::TEXT_DISABLED),
        );
    }
    if !it.value.is_empty() {
        // Right-aligned in its cell: the digits stay put as the value moves.
        let vc = if hidden {
            color::TEXT_DISABLED
        } else {
            color::TEXT_PRIMARY
        };
        let g = ui
            .painter()
            .layout_no_wrap(it.value.clone(), font::LABEL.font_id(), vc);
        ui.painter().galley(
            egui::pos2(
                rect.right() - pad - g.size().x,
                rect.center().y - g.size().y / 2.0,
            ),
            g,
            vc,
        );
    }
    c::focus_ring(ui, &r, rect, radius::CONTROL);
    relabel(&r, egui::WidgetType::Checkbox, &s.label, Some(!hidden));
    let r = r.on_hover_text(format!(
        "{}{}: click to {} · Alt-click to show only this series",
        s.label,
        if it.value.is_empty() {
            String::new()
        } else {
            format!(" = {}", it.value)
        },
        if hidden { "show" } else { "hide" }
    ));
    if r.clicked() {
        if ui.input(|i| i.modifiers.alt) {
            solo(st, &s.id, all);
        } else if hidden {
            st.hidden.remove(&s.id);
        } else {
            st.hidden.insert(s.id.clone());
        }
    }
    st.legend_items.push(LegendItem {
        id: s.id.clone(),
        label: it.name.clone(),
        value: it.value.clone(),
        hidden,
        overflowed: in_list,
    });
    // × at the item's end, shown while the item is hovered (a list row in
    // "+N more" always shows it); its place is always there for keyboards
    // and screen readers.
    if removable {
        let x_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - pad - size::ICON / 2.0, rect.center().y),
            egui::Vec2::splat(size::ICON),
        );
        let xr = ui.interact(x_rect, r.id.with("remove"), Sense::click());
        if hot || in_list || xr.has_focus() {
            ui.painter()
                .rect_filled(x_rect.expand(space::S01), radius::CONTROL, color::LAYER_01);
            ui.painter().rect_filled(
                x_rect.expand(space::S01),
                radius::CONTROL,
                if xr.hovered() {
                    color::BACKGROUND_HOVER
                } else {
                    color::TRANSPARENT
                },
            );
            icons::paint(ui, x_rect, Icon::Close, size::ICON, color::ICON_PRIMARY);
        }
        relabel(
            &xr,
            egui::WidgetType::Button,
            &format!("Remove {} from this view", s.label),
            None,
        );
        if xr
            .on_hover_text(format!("Remove {} from this view", s.label))
            .clicked()
        {
            out.remove = Some(s.id.clone());
        }
    }
    if it.preview {
        let r = if it.compact {
            icons::icon_button(ui, Icon::Pin, "Keep this series on the view")
        } else {
            c::button(
                ui,
                c::ButtonKind::Ghost,
                c::ControlSize::Xs,
                Some(Icon::Pin),
                "Keep",
            )
            .on_hover_text("Keep this series on the view")
        };
        relabel(
            &r,
            egui::WidgetType::Button,
            &format!("Keep {}", s.label.trim_end_matches(" (preview)")),
            None,
        );
        if r.clicked() {
            out.keep = Some(s.id.clone());
        }
    }
}

/// Alt-click: show only `id`; on the series already shown alone, show all.
pub fn solo(st: &mut ChartState, id: &str, all: &[String]) {
    let alone = !st.hidden.contains(id)
        && all
            .iter()
            .filter(|k| *k != id)
            .all(|k| st.hidden.contains(k));
    if alone {
        st.hidden.clear();
    } else {
        st.hidden = all.iter().filter(|k| *k != id).cloned().collect();
    }
}

/// The plot line style of a dash pattern (`ChartSeries::pattern`).
pub fn line_style(pattern: u8) -> LineStyle {
    match pattern {
        2 => LineStyle::Dotted {
            spacing: plot_tokens::DOT_SPACING,
        },
        3 => LineStyle::Dashed {
            length: plot_tokens::DASH_SHORT,
        },
        4 => LineStyle::Dashed {
            length: plot_tokens::DASH_LONG,
        },
        _ => LineStyle::Dashed {
            length: plot_tokens::DASH,
        },
    }
}

/// A line sample in a legend: solid (`None`) or the series' dash pattern.
pub fn swatch_pattern(
    ui: &Ui,
    rect: egui::Rect,
    color: Color32,
    pattern: Option<u8>,
    hidden: bool,
) {
    let y = rect.center().y;
    let (a, b) = (egui::pos2(rect.left(), y), egui::pos2(rect.right(), y));
    let color = if hidden { color::TEXT_DISABLED } else { color };
    let w = if hidden {
        stroke::BORDER
    } else {
        stroke::FOCUS
    };
    let p = ui.painter();
    // A swatch is short: its dashes are scaled to show the pattern twice.
    let scale = rect.width() / (2.0 * plot_tokens::DASH_LONG);
    match pattern {
        None => {
            p.line_segment([a, b], egui::Stroke::new(w, color));
        }
        Some(2) => {
            p.extend(egui::Shape::dotted_line(
                &[a, b],
                color,
                plot_tokens::DOT_SPACING * 0.6,
                w / 2.0 + 0.5,
            ));
        }
        Some(pat) => {
            let len = match pat {
                3 => plot_tokens::DASH_SHORT,
                4 => plot_tokens::DASH_LONG,
                _ => plot_tokens::DASH,
            } * scale.max(0.3);
            p.extend(egui::Shape::dashed_line(
                &[a, b],
                egui::Stroke::new(w, color),
                len,
                len * 0.62,
            ));
        }
    }
}

// ── the stacked plots ───────────────────────────────────────────────────

/// Draw one plot's charts.  `cursor_x` is the display-unit x of the time cursor.
pub fn plots(
    ui: &mut Ui,
    spec: &ChartSpec,
    id_salt: &str,
    st: &mut ChartState,
    cursor_x: Option<f64>,
    height_cap: Option<(f32, f32)>,
    out: &mut ChartOutcome,
) {
    let link = Id::new(("chart-link", id_salt, st.reset_nonce));
    let n_groups = spec.groups.len();
    let window_h = ui.ctx().content_rect().height();
    // Given the room (the dock, the Results tab's page), the automatic
    // height fills it: the stack shares it, each plot at least readable.
    let auto = height_cap.map_or_else(
        || default_plot_height(window_h, n_groups),
        |(cap, min)| {
            let gaps = theme::SPACE_SM * n_groups.saturating_sub(1) as f32;
            ((cap - gaps) / n_groups.max(1) as f32).max(min)
        },
    );
    let height = st.height.unwrap_or(auto);
    let markers = st.markers_on(spec);
    let zoom = st.pending_zoom.take();
    let prev_hover = st.hover_x;
    let mut hover_now: Option<f64> = None;
    // A press within a few pixels of the time cursor drags the cursor (the
    // shared time index) instead of panning or zooming the plot.
    let (pressed, origin, down, pointer) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.press_origin(),
            i.pointer.primary_down(),
            i.pointer.latest_pos(),
        )
    });
    let near_cursor = |p: egui::Pos2| {
        st.cursor_screen
            .iter()
            .any(|(r, x)| r.contains(p) && (p.x - x).abs() <= plot_tokens::CURSOR_GRAB)
    };
    if cursor_x.is_some() && pressed && origin.is_some_and(near_cursor) {
        st.scrubbing = true;
    }
    if !down {
        st.scrubbing = false;
    }
    let cursor_hot = cursor_x.is_some() && (st.scrubbing || pointer.is_some_and(near_cursor));
    if cursor_hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let scrubbing = st.scrubbing && cursor_x.is_some();
    // Gestures: a drag zooms a box, Shift + drag pans, Ctrl + wheel or pinch
    // zooms, a double-click fits.
    let shift = ui.input(|i| i.modifiers.shift);
    let (tick_x, tick_y) = crate::ui::plot_grid::spacing(ui);
    let mut cursor_screen = Vec::new();
    st.plot_rects.clear();
    st.plot_bounds.clear();
    st.drawn_references.clear();
    st.y_titles = spec.groups.iter().map(|g| g.y_label.clone()).collect();
    st.drawn = spec
        .groups
        .iter()
        .flat_map(|g| &g.series)
        .map(|s| DrawnSeries {
            id: s.id.clone(),
            label: s.label.clone(),
            color: s.color.clone(),
            dashed: s.dashed,
            pattern: s.pattern,
        })
        .collect();

    for (gi, g) in spec.groups.iter().enumerate() {
        let mut click_x: Option<f64> = None;
        let last = gi + 1 == n_groups;
        let log = st.log_y && group_log_ok(g);
        let mut plot = Plot::new(Id::new(("chart", id_salt, gi, st.reset_nonce)))
            .height(height)
            // Room at the right for the last tick label and the cursor at
            // the end of the run.
            .width((ui.available_width() - plot_tokens::RIGHT_INSET).max(0.0))
            .allow_scroll(false)
            .allow_double_click_reset(true)
            .allow_drag(shift && !scrubbing)
            .allow_boxed_zoom(!shift && !scrubbing)
            .boxed_zoom_pointer_button(PointerButton::Primary)
            .show_x(false)
            .show_y(false)
            .link_axis(link, Vec2b::new(true, false))
            .show_axes([true, true])
            // A time axis fits the run exactly (the cursor at the end sits
            // on the last sample, not in padding); a spatial one keeps a
            // little room so its end markers are whole.
            .set_margin_fraction(Vec2::new(
                if spec.x_is_time {
                    0.0
                } else {
                    plot_tokens::SPATIAL_X_MARGIN
                },
                plot_tokens::Y_MARGIN,
            ));
        // A time axis spans the whole run even where every series is
        // undefined (quality before the fluid turns two-phase).
        if spec.x_is_time
            && let (Some(a), Some(b)) = (spec.x.first(), spec.x.last())
        {
            plot = plot.include_x(*a).include_x(*b);
        }
        // Labels sit at the ticks `plot_grid::ticked` places (never closer
        // than they fit), always at full strength.
        let mut x_hints = AxisHints::new_x()
            .label_spacing(1.0..=2.0)
            .formatter(|mark, _| tick_text(mark.value, mark.step_size));
        if last {
            x_hints = x_hints.label(spec.x_label.clone());
        }
        let mut y_hints = AxisHints::new_y()
            .label(if log {
                format!("{} · log", g.y_label)
            } else {
                g.y_label.clone()
            })
            .min_thickness(plot_tokens::Y_AXIS_WIDTH)
            .label_spacing(1.0..=2.0)
            .formatter(|mark, _| tick_text(mark.value, mark.step_size));
        if log {
            y_hints = y_hints.formatter(|mark, _| fmt(10f64.powf(mark.value)));
        }
        plot = crate::ui::plot_grid::ticked(plot, tick_x, tick_y, log)
            .custom_x_axes(vec![x_hints])
            .custom_y_axes(vec![y_hints]);

        let line_width = st.line_width;
        let grid_on = st.grid;
        let hovered_series = st.hovered_series.clone();
        let hidden = &st.hidden;
        let grid = match (grid_on, log) {
            (false, _) => crate::ui::plot_grid::Grid::None,
            (true, false) => crate::ui::plot_grid::Grid::Linear,
            (true, true) => crate::ui::plot_grid::Grid::LogY,
        };
        // The cursor goes under the series (plot_grid paints it with the
        // background), so it never hides the samples it sits on.
        let cursor = cursor_x.map(|x| (x, cursor_hot));
        let resp = crate::ui::plot_grid::show_with_cursor(ui, plot, grid, cursor, |plot_ui| {
            if gi == 0
                && let Some(f) = zoom
            {
                let b = plot_ui.plot_bounds();
                let centre = PlotPoint::new(
                    (b.min()[0] + b.max()[0]) / 2.0,
                    (b.min()[1] + b.max()[1]) / 2.0,
                );
                plot_ui.zoom_bounds(Vec2::new(f, 1.0), centre);
            }
            for s in g.series.iter().filter(|s| !hidden.contains(&s.id)) {
                let color = color32(&s.color);
                let ys = if log {
                    log10_values(&s.values)
                } else {
                    s.values.clone()
                };
                let highlighted = hovered_series.as_deref() == Some(s.id.as_str());
                for piece in pieces(&spec.x, &ys, s.step) {
                    let mut line = Line::new(&s.label, PlotPoints::from(piece))
                        .color(color)
                        .width(line_width)
                        .highlight(highlighted);
                    if s.dashed {
                        line = line.style(line_style(s.pattern));
                    }
                    plot_ui.line(line);
                }
                if markers {
                    let pts: Vec<[f64; 2]> = spec
                        .x
                        .iter()
                        .zip(&ys)
                        .filter(|(x, y)| x.is_finite() && y.is_finite())
                        .map(|(x, y)| [*x, *y])
                        .collect();
                    plot_ui.points(
                        Points::new(&s.label, PlotPoints::from(pts))
                            .color(color)
                            .radius(2.8_f32)
                            .filled(!s.dashed),
                    );
                }
            }
            if st.crosshair
                && let Some(hx) = prev_hover
                && let Some(i) = nearest(&spec.x, hx)
            {
                let x = spec.x[i];
                plot_ui.vline(
                    VLine::new("crosshair", x)
                        .color(theme::with_alpha(theme::TEXT_1, 110))
                        .width(1.0_f32)
                        .allow_hover(false),
                );
                for s in g.series.iter().filter(|s| !hidden.contains(&s.id)) {
                    let v = s.values.get(i).copied().unwrap_or(f64::NAN);
                    let y = if log { v.log10() } else { v };
                    if x.is_finite() && y.is_finite() {
                        plot_ui.points(
                            Points::new("sample", PlotPoints::from(vec![[x, y]]))
                                .color(color32(&s.color))
                                .radius(4.2_f32)
                                .allow_hover(false),
                        );
                    }
                }
            }
            if plot_ui.response().hovered()
                && let Some(p) = plot_ui.pointer_coordinate()
            {
                hover_now = nearest(&spec.x, p.x).map(|i| spec.x[i]);
            }
            if plot_ui.response().clicked() && !scrubbing {
                click_x = plot_ui.pointer_coordinate().map(|p| p.x);
            }
        });
        if click_x.is_some() {
            out.clicked_x = click_x;
        }
        let zoom_input =
            resp.response.hovered() && ui.input(|i| (i.zoom_delta() - 1.0).abs() > 1e-4);
        if (resp.response.dragged() && !scrubbing) || zoom_input {
            st.zoomed = true;
        }
        if resp.response.double_clicked() {
            st.zoomed = false;
        }
        st.plot_rects.push(resp.response.rect);
        if gi == 0 && !spec.x_names.is_empty() {
            st.drawn_names = paint_x_names(ui, &resp.transform, &spec.x_names);
        }
        let b = resp.transform.bounds();
        st.plot_bounds.push((b.min(), b.max()));
        if gi == 0 {
            let h = f64::from(resp.transform.frame().height());
            st.y_ticks = if log {
                crate::ui::plot_grid::log_marks(b.min()[1], b.max()[1], h)
                    .into_iter()
                    .map(|(v, _)| 10f64.powf(v))
                    .collect()
            } else {
                crate::state::chart_math::axis_ticks(b.min()[1], b.max()[1], h, tick_y).1
            };
        }
        if last {
            let frame = *resp.transform.frame();
            st.x_ticks = crate::state::chart_math::axis_ticks(
                b.min()[0],
                b.max()[0],
                f64::from(frame.width()),
                tick_x,
            )
            .1
            .into_iter()
            .map(|v| resp.transform.position_from_point_x(v))
            .collect();
        }
        if !g.references.is_empty() {
            let shown: Vec<&ChartSeries> = g
                .series
                .iter()
                .filter(|s| !st.hidden.contains(&s.id))
                .collect();
            let range = finite_range(shown.iter().flat_map(|s| s.values.iter()));
            let (_, unit) = split_unit(&g.y_label);
            let b = resp.transform.bounds();
            let mut placed = Vec::new();
            for r in &g.references {
                let inside = st.references
                    && !st.hidden.contains(&r.id)
                    && range.is_some_and(|(lo, hi)| g.references_in(lo, hi).any(|x| x.id == r.id));
                let v = if log { r.value.log10() } else { r.value };
                let drawn = inside && v >= b.min()[1] && v <= b.max()[1];
                if drawn {
                    let y = resp.transform.position_from_point_y(v);
                    let text = format!(
                        "{} {}{}",
                        r.label,
                        fmt(r.value),
                        unit.map(|u| format!(" {u}")).unwrap_or_default()
                    );
                    paint_reference(ui, *resp.transform.frame(), y, text, &mut placed);
                }
                st.drawn_references.push((r.label.clone(), drawn));
            }
        }
        if let Some(cx) = cursor_x {
            let x = resp
                .transform
                .position_from_point(&PlotPoint::new(cx, 0.0))
                .x;
            cursor_screen.push((resp.response.rect, x));
            let frame = *resp.transform.frame();
            let visible = (frame.left() - 1.0..=frame.right() + 1.0).contains(&x);
            if gi == 0 {
                st.cursor_visible = visible;
                if visible {
                    paint_cursor_handle(ui, frame, x, cursor_hot);
                }
            }
            if scrubbing
                && let Some(p) = pointer
                && resp.response.rect.x_range().contains(p.x)
            {
                out.scrub_x = Some(resp.transform.value_from_position(p).x);
            }
        }
        if resp.response.hovered() && crate::ui::ctx::shortcuts_allowed(ui.ctx()) {
            let keys = ui.input(|i| {
                [
                    (egui::Key::ArrowLeft, CursorMove::Left),
                    (egui::Key::ArrowRight, CursorMove::Right),
                    (egui::Key::Home, CursorMove::Home),
                    (egui::Key::End, CursorMove::End),
                ]
                .into_iter()
                .find(|(k, _)| i.key_pressed(*k))
                .map(|(_, m)| m)
            });
            if keys.is_some() {
                out.cursor_move = keys;
            }
        }
        if st.crosshair
            && let Some(px) = hover_now
            && resp.response.hovered()
            && let Some(i) = nearest(&spec.x, px)
        {
            let hidden = st.hidden.clone();
            resp.response
                .on_hover_ui_at_pointer(|ui| readout(ui, spec, g, i, &hidden));
        }
        if !last {
            ui.add_space(theme::SPACE_SM);
        }
    }
    if hover_now != prev_hover {
        // The rule follows the pointer one frame behind: one more frame when
        // the nearest sample changes, none while the pointer rests.
        ui.ctx().request_repaint();
    }
    st.hover_x = hover_now;
    st.cursor_x = cursor_x;
    st.cursor_screen = cursor_screen;
}

/// A profile's station names along the top of its first plot, each over a
/// short tick at its station, skipping those that would touch a neighbour
/// (the first and the last are placed first, so the path's ends are
/// always named).  Returns the names drawn.
fn paint_x_names(ui: &Ui, t: &egui_plot::PlotTransform, names: &[(f64, String)]) -> Vec<String> {
    let frame = *t.frame();
    let p = ui.painter().with_clip_rect(frame);
    let mut order: Vec<usize> = (0..names.len()).collect();
    if names.len() > 1 {
        order.swap(1, names.len() - 1);
    }
    let mut placed: Vec<(egui::Rect, usize)> = Vec::new();
    for i in order {
        let (x, name) = &names[i];
        let sx = t.position_from_point_x(*x);
        if !(frame.left() - 0.5..=frame.right() + 0.5).contains(&sx) {
            continue;
        }
        let g = p.layout_no_wrap(name.clone(), font::LABEL.font_id(), color::TEXT_HELPER);
        let sz = g.size();
        let left =
            (sx - sz.x / 2.0).clamp(frame.left() + space::S01, frame.right() - space::S01 - sz.x);
        let r = egui::Rect::from_min_size(egui::pos2(left, frame.top() + space::S02), sz);
        if placed
            .iter()
            .any(|(q, _)| q.expand(space::S02).intersects(r))
        {
            continue;
        }
        let x = p.round_to_pixel_center(sx);
        p.line_segment(
            [
                egui::pos2(x, frame.top()),
                egui::pos2(x, frame.top() + space::S02),
            ],
            stroke::border(color::TEXT_HELPER),
        );
        p.rect_filled(
            r.expand(space::S01),
            radius::CONTROL,
            color::PLOT_LABEL_BACKDROP,
        );
        p.galley(r.min, g, color::TEXT_HELPER);
        placed.push((r, i));
    }
    placed.sort_by_key(|(_, i)| *i);
    placed
        .into_iter()
        .map(|(_, i)| names[i].1.clone())
        .collect()
}

/// The time cursor's handle: a small accent tab at the top of the data
/// area, kept inside it at either end of the run, larger while the
/// pointer is on the cursor (it can be dragged).
fn paint_cursor_handle(ui: &Ui, frame: egui::Rect, x: f32, hot: bool) {
    let w = if hot {
        plot_tokens::CURSOR_HANDLE_HOT
    } else {
        plot_tokens::CURSOR_HANDLE
    };
    let half = w / 2.0;
    let cx = x.clamp(frame.left() + half, frame.right() - half);
    let top = frame.top();
    let p = ui.painter().with_clip_rect(frame);
    p.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(cx - half, top),
            egui::pos2(cx + half, top),
            egui::pos2(cx + half, top + half),
            egui::pos2(x.clamp(frame.left(), frame.right()), top + w),
            egui::pos2(cx - half, top + half),
        ],
        color::PLOT_CURSOR,
        egui::Stroke::NONE,
    ));
}

/// A boundary reference: a 1 px line dashed on whole pixels (so the dashes
/// never alias into a broken pattern) across the data area, its name and
/// value at the right edge, above the line (below it when another label is
/// there), on a backdrop that keeps it readable over the curves.
fn paint_reference(ui: &Ui, frame: egui::Rect, y: f32, text: String, placed: &mut Vec<egui::Rect>) {
    let p = ui.painter().with_clip_rect(frame);
    let y = p.round_to_pixel_center(y);
    let line = stroke::border(color::PLOT_REFERENCE);
    let mut x = {
        use egui::emath::GuiRounding as _;
        frame.left().round_to_pixels(p.pixels_per_point())
    };
    while x < frame.right() {
        let end = (x + plot_tokens::REFERENCE_DASH).min(frame.right());
        p.line_segment([egui::pos2(x, y), egui::pos2(end, y)], line);
        x += plot_tokens::REFERENCE_DASH + plot_tokens::REFERENCE_GAP;
    }
    let galley = p.layout_no_wrap(text, font::LABEL.font_id(), color::PLOT_REFERENCE);
    let sz = galley.size();
    let above = egui::Rect::from_min_size(
        egui::pos2(frame.right() - space::S02 - sz.x, y - space::S01 - sz.y),
        sz,
    );
    let below = above.translate(egui::vec2(0.0, sz.y + 2.0 * space::S01));
    if let Some(r) = [above, below]
        .into_iter()
        .find(|r| frame.contains_rect(*r) && !placed.iter().any(|q: &egui::Rect| q.intersects(*r)))
    {
        p.rect_filled(
            r.expand(space::S01),
            radius::CONTROL,
            color::PLOT_LABEL_BACKDROP,
        );
        p.galley(r.min, galley, color::PLOT_REFERENCE);
        placed.push(r);
    }
}

/// The hover readout: the sample's x, then each visible series' value and unit.
fn readout(ui: &mut Ui, spec: &ChartSpec, g: &ChartGroup, i: usize, hidden: &HashSet<String>) {
    let (x_name, x_unit) = split_unit(&spec.x_label);
    let unit_of = |u: Option<&str>| u.map(|u| format!(" {u}")).unwrap_or_default();
    ui.label(RichText::new(format!("{x_name} = {}{}", fmt(spec.x[i]), unit_of(x_unit))).strong());
    let (_, y_unit) = split_unit(&g.y_label);
    let mut shown = 0;
    egui::Grid::new("chart-readout")
        .num_columns(3)
        .spacing([8.0, 2.0])
        .show(ui, |ui| {
            for s in g.series.iter().filter(|s| !hidden.contains(&s.id)) {
                let v = s.values.get(i).copied().unwrap_or(f64::NAN);
                icons::swatch(ui, color32(&s.color), s.dashed, false);
                ui.label(RichText::new(&s.label).small().color(theme::TEXT_2));
                ui.label(RichText::new(if v.is_finite() {
                    format!("{}{}", fmt(v), unit_of(y_unit))
                } else {
                    "—".into()
                }));
                ui.end_row();
                shown += 1;
            }
        });
    if shown == 0 {
        ui.label(
            RichText::new("All series hidden")
                .small()
                .color(theme::TEXT_3),
        );
    }
}

#[allow(dead_code)]
fn series_ref(_: &ChartSeries) {}
