//! The interactive chart (the `egui_plot` replacement of `InteractiveChart.tsx`).
//!
//! One plot per quantity, stacked and sharing the x axis.  Interaction:
//! drag pans, Ctrl + scroll or pinch zooms, a secondary-button drag box-zooms,
//! double-click or **Reset zoom** returns to the full range, the pointer shows a
//! tooltip with the nearest sample of every visible series, a click sets the
//! cursor (the time index on a transient plot), and ←/→/Home/End move the cursor
//! while the chart is hovered.  The legend toggles series, offers Show all /
//! Hide all, and "Locate" selects the element on the diagram.
//!
//! The TypeScript chart box-zoomed on a primary drag; here a primary drag pans
//! (what a plot widget users expect) and the box zoom moved to the secondary
//! button, an `egui_plot` constraint.

use std::collections::HashSet;

use egui::{Color32, Id, RichText, Ui, Vec2b};
use egui_plot::{Line, LineStyle, Plot, PlotPoints, VLine};

use crate::state::chart_export::{ChartGroup, ChartSeries, ChartSpec, chart_csv, chart_svg};
use crate::state::chart_math::hex_rgb;
use crate::state::ids::safe_filename;
use crate::state::selection::Selection;
use crate::ui::theme;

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
}

/// Per-plot chart state.
#[derive(Debug, Default)]
pub struct ChartState {
    pub hidden: HashSet<String>,
    /// Bumping the nonce gives the plots fresh ids, i.e. resets zoom.
    pub reset_nonce: u64,
}

pub fn color32(hex: &str) -> Color32 {
    let [r, g, b] = hex_rgb(hex);
    Color32::from_rgb(r, g, b)
}

/// Line pieces of a series: contiguous finite runs (a NaN breaks the line);
/// stairs hold each value until the next sample.
fn pieces(xs: &[f64], ys: &[f64], step: bool) -> Vec<Vec<[f64; 2]>> {
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut cur: Vec<[f64; 2]> = Vec::new();
    for (i, (&x, &y)) in xs.iter().zip(ys).enumerate() {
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
        let _ = i;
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

/// Draw one plot's charts.  `cursor_x` is the display-unit x of the time cursor.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    spec: &ChartSpec,
    id_salt: &str,
    st: &mut ChartState,
    cursor_x: Option<f64>,
    height: f32,
    provenance: &dyn Fn() -> Vec<String>,
    footer: &dyn Fn() -> String,
    file_stem: &str,
) -> ChartOutcome {
    let mut out = ChartOutcome::default();
    // ── legend and tools ────────────────────────────────────────────────
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("Show all").clicked() {
            st.hidden.clear();
        }
        if ui.small_button("Hide all").clicked() {
            st.hidden = spec
                .groups
                .iter()
                .flat_map(|g| g.series.iter().map(|s| s.id.clone()))
                .collect();
        }
        if ui
            .small_button("Reset zoom")
            .on_hover_text("Return to the full range (or double-click the chart)")
            .clicked()
        {
            st.reset_nonce += 1;
        }
        if ui
            .small_button("CSV")
            .on_hover_text("Download the visible series (display units, provenance header)")
            .clicked()
        {
            let text = chart_csv(spec, &|id| st.hidden.contains(id), &provenance());
            out.export = Some((
                format!(
                    "{}-{}.csv",
                    safe_filename(file_stem),
                    safe_filename(&spec.title)
                ),
                text,
                "CSV",
                "csv",
            ));
        }
        if ui
            .small_button("SVG")
            .on_hover_text("Download an SVG with legend and provenance footer")
            .clicked()
        {
            let text = chart_svg(spec, &|id| st.hidden.contains(id), &footer(), true);
            out.export = Some((
                format!(
                    "{}-{}.svg",
                    safe_filename(file_stem),
                    safe_filename(&spec.title)
                ),
                text,
                "SVG image",
                "svg",
            ));
        }
        if ui
            .small_button("SVG (light)")
            .on_hover_text("Light background, for reports")
            .clicked()
        {
            let text = chart_svg(spec, &|id| st.hidden.contains(id), &footer(), false);
            out.export = Some((
                format!(
                    "{}-{}-light.svg",
                    safe_filename(file_stem),
                    safe_filename(&spec.title)
                ),
                text,
                "SVG image",
                "svg",
            ));
        }
    });
    ui.horizontal_wrapped(|ui| {
        for g in &spec.groups {
            for s in &g.series {
                let hidden = st.hidden.contains(&s.id);
                let c = color32(&s.color);
                let mut label = RichText::new(&s.label).small();
                label = if hidden {
                    label.strikethrough().color(theme::TEXT_3)
                } else {
                    label.color(theme::TEXT_1)
                };
                let swatch = if s.dashed { "┄┄" } else { "━━" };
                let r = ui.add(
                    egui::Button::new(RichText::new(format!("{swatch} ")).color(if hidden {
                        theme::TEXT_3
                    } else {
                        c
                    }))
                    .frame(false),
                );
                let r2 = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
                if r.clicked() || r2.clicked() {
                    if hidden {
                        st.hidden.remove(&s.id);
                    } else {
                        st.hidden.insert(s.id.clone());
                    }
                }
                if let Some(sel) = &s.locate
                    && ui
                        .small_button("Locate")
                        .on_hover_text(format!("Locate {} on the diagram", s.label))
                        .clicked()
                {
                    out.locate = Some(sel.clone());
                }
                ui.add_space(6.0);
            }
        }
    });

    // ── the stacked plots ───────────────────────────────────────────────
    let link = Id::new(("chart-link", id_salt, st.reset_nonce));
    let n_groups = spec.groups.len();
    for (gi, g) in spec.groups.iter().enumerate() {
        let mut hover_x: Option<f64> = None;
        let mut click_x: Option<f64> = None;
        let last = gi + 1 == n_groups;
        let plot = Plot::new(Id::new(("chart", id_salt, gi, st.reset_nonce)))
            .height(height)
            .allow_scroll(false)
            .allow_double_click_reset(true)
            .y_axis_label(&g.y_label)
            .y_axis_min_width(46.0)
            .link_axis(link, Vec2b::new(true, false))
            .link_cursor(link, Vec2b::new(true, false))
            .show_axes([true, true]);
        let plot = if last {
            plot.x_axis_label(&spec.x_label)
        } else {
            plot
        };
        let resp = plot.show(ui, |plot_ui| {
            for s in g.series.iter().filter(|s| !st.hidden.contains(&s.id)) {
                let color = color32(&s.color);
                for piece in pieces(&spec.x, &s.values, s.step) {
                    let mut line = Line::new(&s.label, PlotPoints::from(piece))
                        .color(color)
                        .width(1.6_f32);
                    if s.dashed {
                        line = line.style(LineStyle::dashed_loose());
                    }
                    plot_ui.line(line);
                }
            }
            if let Some(cx) = cursor_x {
                plot_ui.vline(VLine::new("cursor", cx).color(theme::SELECT).width(1.0_f32));
            }
            hover_x = plot_ui.pointer_coordinate().map(|p| p.x);
            if plot_ui.response().clicked() {
                click_x = hover_x;
            }
        });
        if click_x.is_some() {
            out.clicked_x = click_x;
        }
        if resp.response.hovered() {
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
        if let Some(px) = hover_x
            && let Some(i) = nearest(&spec.x, px)
        {
            resp.response
                .on_hover_ui_at_pointer(|ui| tooltip(ui, spec, g, i, &st.hidden));
        }
        if gi + 1 < n_groups {
            ui.add_space(4.0);
        }
    }
    out
}

fn tooltip(ui: &mut Ui, spec: &ChartSpec, g: &ChartGroup, i: usize, hidden: &HashSet<String>) {
    ui.label(RichText::new(format!("{} = {}", spec.x_label, fmt(spec.x[i]))).strong());
    for s in g.series.iter().filter(|s| !hidden.contains(&s.id)) {
        let v = s.values.get(i).copied().unwrap_or(f64::NAN);
        ui.horizontal(|ui| {
            ui.label(RichText::new("●").color(color32(&s.color)));
            ui.label(format!(
                "{}: {}",
                s.label,
                if v.is_finite() { fmt(v) } else { "—".into() }
            ));
        });
    }
}

#[allow(dead_code)]
fn series_ref(_: &ChartSeries) {}
