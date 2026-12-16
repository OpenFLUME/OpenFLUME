//! Chart exports (the pure half of `InteractiveChart.tsx` exports): CSV of the
//! visible series in display units, and a self-contained SVG with legend and a
//! provenance footer.  PNG export is not ported (the web build offers SVG, which
//! every report tool imports).

use super::csv::{CsvValue, csv_row};
use super::js_fmt::to_precision;

/// One drawable series, values aligned to the chart's shared `x`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSeries {
    pub id: String,
    pub label: String,
    /// Display colour `#rrggbb`.
    pub color: String,
    pub dashed: bool,
    /// The dash of a dashed line: 0 or 1 dashed, 2 dotted, 3 short
    /// dashes, 4 long dashes (`plot_view::overlay_pattern`).
    pub pattern: u8,
    /// Stairs rather than a line.
    pub step: bool,
    /// Display-unit values (NaN where the series has no point).
    pub values: Vec<f64>,
    /// The element a click on the legend's locate button selects.
    pub locate: Option<super::selection::Selection>,
}

/// A constant boundary value drawn as a labelled reference line, not a
/// series: it never widens the axis, has no legend item, and is drawn only
/// where it falls inside the plotted range.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartReference {
    /// The channel key (what the hidden set and the toggle name).
    pub id: String,
    /// The element's name ("Ambient").
    pub label: String,
    /// The constant, in the group's display unit.
    pub value: f64,
}

/// One y axis (a quantity) of a plot, in display units.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartGroup {
    pub y_label: String,
    pub series: Vec<ChartSeries>,
    pub references: Vec<ChartReference>,
}

impl ChartGroup {
    /// The references inside `[lo, hi]` (a small tolerance keeps a
    /// reference that equals the data's end).
    pub fn references_in(&self, lo: f64, hi: f64) -> impl Iterator<Item = &ChartReference> {
        let tol = (hi - lo).abs() * 1e-9;
        self.references
            .iter()
            .filter(move |r| r.value.is_finite() && r.value >= lo - tol && r.value <= hi + tol)
    }
}

/// The finite range of `values`, `None` when there is none.
pub fn finite_range<'a>(values: impl IntoIterator<Item = &'a f64>) -> Option<(f64, f64)> {
    values
        .into_iter()
        .filter(|v| v.is_finite())
        .fold(None, |acc, &v| match acc {
            None => Some((v, v)),
            Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
        })
}

/// A plot ready to draw and export.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSpec {
    pub title: String,
    pub x_label: String,
    /// Display-unit x values, ascending.
    pub x: Vec<f64>,
    pub groups: Vec<ChartGroup>,
    /// Whether x is the transient sample axis (a time cursor applies).
    pub x_is_time: bool,
    /// Named places along x (a profile's stations: the node names along
    /// the path), in display units.
    pub x_names: Vec<(f64, String)>,
}

fn num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let r: f64 = to_precision(v, 12).parse().unwrap_or(v);
    openflume_core::js_compat::js_number_to_string(r)
}

/// CSV of the visible series: `x` plus one column per series (`label (y axis)`),
/// blank cells where a series has no point, `#` provenance comments above.
pub fn chart_csv(spec: &ChartSpec, hidden: &dyn Fn(&str) -> bool, provenance: &[String]) -> String {
    let visible: Vec<(&ChartGroup, &ChartSeries)> = spec
        .groups
        .iter()
        .flat_map(|g| g.series.iter().map(move |s| (g, s)))
        .filter(|(_, s)| !hidden(&s.id))
        .collect();
    let mut header: Vec<String> = vec![spec.x_label.clone()];
    header.extend(
        visible
            .iter()
            .map(|(g, s)| format!("{} ({})", s.label, g.y_label)),
    );
    let hv: Vec<CsvValue> = header.iter().map(|h| CsvValue::Text(h)).collect();
    let mut lines: Vec<String> = provenance.to_vec();
    lines.push(csv_row(&hv));
    for (i, x) in spec.x.iter().enumerate() {
        let mut row = vec![num(*x)];
        row.extend(
            visible
                .iter()
                .map(|(_, s)| num(s.values.get(i).copied().unwrap_or(f64::NAN))),
        );
        let rv: Vec<CsvValue> = row.iter().map(|c| CsvValue::Text(c)).collect();
        lines.push(csv_row(&rv));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A self-contained SVG (dark or light) of every group, with a legend and the
/// provenance footer.
pub fn chart_svg(
    spec: &ChartSpec,
    hidden: &dyn Fn(&str) -> bool,
    footer: &str,
    dark: bool,
) -> String {
    let (bg, fg, grid, reference) = if dark {
        ("#171717", "#e6e6e6", "#3a3a3a", "#8d8d8d")
    } else {
        ("#ffffff", "#1a1a1a", "#d0d0d0", "#6f6f6f")
    };
    let (w, h_plot, margin_l, margin_r, margin_t, margin_b) =
        (900.0, 260.0, 70.0, 20.0, 34.0, 44.0);
    let groups: Vec<&ChartGroup> = spec
        .groups
        .iter()
        .filter(|g| g.series.iter().any(|s| !hidden(&s.id)))
        .collect();
    let legend_rows = groups
        .iter()
        .map(|g| g.series.iter().filter(|s| !hidden(&s.id)).count())
        .sum::<usize>();
    let total_h = 24.0
        + groups.len() as f64 * (h_plot + margin_t + margin_b)
        + 18.0 * legend_rows as f64
        + 40.0;
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{total_h}\" viewBox=\"0 0 {w} {total_h}\" font-family=\"sans-serif\" font-size=\"12\">\n<rect width=\"100%\" height=\"100%\" fill=\"{bg}\"/>\n<text x=\"12\" y=\"18\" fill=\"{fg}\" font-size=\"14\" font-weight=\"600\">{}</text>\n",
        esc(&spec.title)
    );
    let finite_x: Vec<f64> = spec.x.iter().copied().filter(|v| v.is_finite()).collect();
    let (x0, x1) = (
        finite_x.iter().copied().fold(f64::INFINITY, f64::min),
        finite_x.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
    let xspan = if x1 > x0 { x1 - x0 } else { 1.0 };
    let mut y_off = 24.0;
    for g in &groups {
        let vals: Vec<f64> = g
            .series
            .iter()
            .filter(|s| !hidden(&s.id))
            .flat_map(|s| s.values.iter().copied())
            .filter(|v| v.is_finite())
            .collect();
        let (mut lo, mut hi) = (
            vals.iter().copied().fold(f64::INFINITY, f64::min),
            vals.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        let (vals_lo, vals_hi) = (lo, hi);
        if !lo.is_finite() || !hi.is_finite() {
            lo = 0.0;
            hi = 1.0;
        }
        if hi <= lo {
            lo -= 1.0;
            hi += 1.0;
        }
        let pad = (hi - lo) * 0.05;
        let (lo, hi) = (lo - pad, hi + pad);
        let (px0, px1) = (margin_l, w - margin_r);
        let (py0, py1) = (y_off + margin_t, y_off + margin_t + h_plot);
        let sx = |x: f64| px0 + (x - x0) / xspan * (px1 - px0);
        let sy = |y: f64| py1 - (y - lo) / (hi - lo) * (py1 - py0);
        s.push_str(&format!("<rect x=\"{px0}\" y=\"{py0}\" width=\"{}\" height=\"{h_plot}\" fill=\"none\" stroke=\"{grid}\"/>\n", px1 - px0));
        for k in 0..=4 {
            let y = lo + (hi - lo) * f64::from(k) / 4.0;
            s.push_str(&format!(
                "<line x1=\"{px0}\" x2=\"{px1}\" y1=\"{0}\" y2=\"{0}\" stroke=\"{grid}\" stroke-width=\"0.5\"/><text x=\"{1}\" y=\"{2}\" fill=\"{fg}\" text-anchor=\"end\">{3}</text>\n",
                sy(y), px0 - 6.0, sy(y) + 4.0, esc(&to_precision(y, 4))
            ));
            let x = x0 + xspan * f64::from(k) / 4.0;
            s.push_str(&format!(
                "<text x=\"{}\" y=\"{}\" fill=\"{fg}\" text-anchor=\"middle\">{}</text>\n",
                sx(x),
                py1 + 16.0,
                esc(&to_precision(x, 4))
            ));
        }
        s.push_str(&format!(
            "<text x=\"{}\" y=\"{}\" fill=\"{fg}\" text-anchor=\"middle\">{}</text>\n",
            (px0 + px1) / 2.0,
            py1 + 34.0,
            esc(&spec.x_label)
        ));
        s.push_str(&format!("<text x=\"14\" y=\"{}\" fill=\"{fg}\" transform=\"rotate(-90 14 {})\" text-anchor=\"middle\">{}</text>\n", (py0 + py1) / 2.0, (py0 + py1) / 2.0, esc(&g.y_label)));
        for ser in g.series.iter().filter(|s| !hidden(&s.id)) {
            let mut d = String::new();
            let mut pen_down = false;
            let mut prev: Option<(f64, f64)> = None;
            for (i, x) in spec.x.iter().enumerate() {
                let y = ser.values.get(i).copied().unwrap_or(f64::NAN);
                if !x.is_finite() || !y.is_finite() {
                    pen_down = false;
                    prev = None;
                    continue;
                }
                if ser.step
                    && let Some((_, py)) = prev
                {
                    d.push_str(&format!("L{:.2} {:.2}", sx(*x), sy(py)));
                }
                d.push_str(&format!(
                    "{}{:.2} {:.2}",
                    if pen_down { "L" } else { "M" },
                    sx(*x),
                    sy(y)
                ));
                pen_down = true;
                prev = Some((*x, y));
            }
            s.push_str(&format!(
                "<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.6\"{}/>\n",
                ser.color,
                if ser.dashed {
                    match ser.pattern {
                        2 => " stroke-dasharray=\"1.6 4\" stroke-linecap=\"round\"",
                        3 => " stroke-dasharray=\"4 2.5\"",
                        4 => " stroke-dasharray=\"18 11\"",
                        _ => " stroke-dasharray=\"10 6\"",
                    }
                } else {
                    ""
                }
            ));
        }
        for r in g.references_in(vals_lo, vals_hi).filter(|r| !hidden(&r.id)) {
            let y = sy(r.value);
            s.push_str(&format!(
                "<line x1=\"{px0}\" x2=\"{px1}\" y1=\"{y:.2}\" y2=\"{y:.2}\" stroke=\"{reference}\" stroke-width=\"1\" stroke-dasharray=\"4 3\"/><text x=\"{}\" y=\"{:.2}\" fill=\"{reference}\" text-anchor=\"end\">{} {}</text>\n",
                px1 - 4.0,
                y - 4.0,
                esc(&r.label),
                esc(&to_precision(r.value, 4))
            ));
        }
        y_off += h_plot + margin_t + margin_b;
        for ser in g.series.iter().filter(|s| !hidden(&s.id)) {
            s.push_str(&format!(
                "<rect x=\"{margin_l}\" y=\"{}\" width=\"14\" height=\"3\" fill=\"{}\"/><text x=\"{}\" y=\"{}\" fill=\"{fg}\">{}</text>\n",
                y_off + 4.0, ser.color, margin_l + 20.0, y_off + 10.0, esc(&ser.label)
            ));
            y_off += 18.0;
        }
    }
    s.push_str(&format!("<text x=\"12\" y=\"{}\" fill=\"{fg}\" font-size=\"10\" opacity=\"0.8\">{}</text>\n</svg>\n", total_h - 12.0, esc(footer)));
    s
}
