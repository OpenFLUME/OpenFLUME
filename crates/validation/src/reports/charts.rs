//! SVG chart renderer of the validation reports (`scripts/lib/report-charts.ts`
//! and the older per-report copies of it).
//!
//! The structure and every coordinate follow the TypeScript renderer; numbers
//! are printed with JavaScript's `String(number)` so a figure regenerated from
//! the same data is byte-identical.  The per-report copies in the TypeScript
//! scripts differ in two details, kept as [`ChartStyle`] so each report
//! reproduces its own figures: the legend width (rounded up in the shared
//! renderer; unrounded and, in the combustion/thermal copies, measured
//! without HTML tags in the older ones) and the side of the bar-chart legend.

use super::jsfmt::{fixed, num};
use openflume_core::math::DetMath;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerShape {
    Circle,
    Square,
    Triangle,
    Diamond,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Line,
    Markers,
    Both,
}

#[derive(Clone, Debug)]
pub struct Series {
    pub label: String,
    pub pts: Vec<(f64, f64)>,
    pub color: &'static str,
    pub mode: Mode,
    pub marker: Option<MarkerShape>,
    pub dash: Option<&'static str>,
}

impl Series {
    pub fn new(label: &str, pts: Vec<(f64, f64)>, color: &'static str, mode: Mode) -> Self {
        Series {
            label: label.to_string(),
            pts,
            color,
            mode,
            marker: None,
            dash: None,
        }
    }
    pub fn line(label: &str, pts: Vec<(f64, f64)>, color: &'static str) -> Self {
        Self::new(label, pts, color, Mode::Line)
    }
    pub fn markers(label: &str, pts: Vec<(f64, f64)>, color: &'static str) -> Self {
        Self::new(label, pts, color, Mode::Markers)
    }
    pub fn both(label: &str, pts: Vec<(f64, f64)>, color: &'static str) -> Self {
        Self::new(label, pts, color, Mode::Both)
    }
    pub fn marker(mut self, m: MarkerShape) -> Self {
        self.marker = Some(m);
        self
    }
    pub fn dash(mut self, d: &'static str) -> Self {
        self.dash = Some(d);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Legend {
    TopRight,
    TopLeft,
    BottomLeft,
    BottomRight,
    CenterLeft,
    CenterRight,
    /// To the right of the plot; the canvas widens to fit.
    OutsideRight,
}

/// Which TypeScript copy of the renderer a report used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartStyle {
    /// `scripts/lib/report-charts.ts`.
    Shared,
    /// The older per-report copies (hydraulics, compressible, …).
    Local,
    /// Combustion/thermal copy: legend width ignores `<…>` tags in labels.
    LocalStripTags,
}

pub struct LineChart {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub series: Vec<Series>,
    pub y_pad: Option<f64>,
    pub x_range: Option<(f64, f64)>,
    pub y_range: Option<(f64, f64)>,
    pub legend: Legend,
    pub style: ChartStyle,
}

impl LineChart {
    pub fn new(title: &str, x_label: &str, y_label: &str, series: Vec<Series>) -> Self {
        LineChart {
            title: title.into(),
            x_label: x_label.into(),
            y_label: y_label.into(),
            series,
            y_pad: None,
            x_range: None,
            y_range: None,
            legend: Legend::TopRight,
            style: ChartStyle::Shared,
        }
    }
    pub fn legend(mut self, l: Legend) -> Self {
        self.legend = l;
        self
    }
    pub fn style(mut self, s: ChartStyle) -> Self {
        self.style = s;
        self
    }
    pub fn y_pad(mut self, p: f64) -> Self {
        self.y_pad = Some(p);
        self
    }
    pub fn x_range(mut self, lo: f64, hi: f64) -> Self {
        self.x_range = Some((lo, hi));
        self
    }
    pub fn y_range(mut self, lo: f64, hi: f64) -> Self {
        self.y_range = Some((lo, hi));
        self
    }
    pub fn render(&self) -> String {
        line_chart(self)
    }
}

fn nice_step(range: f64, target_ticks: f64) -> f64 {
    let raw = range / f64::max(1.0, target_ticks);
    let mag = 10f64.dpowf(raw.dlog10().floor());
    let norm = raw / mag;
    if norm <= 1.0 {
        mag
    } else if norm <= 2.0 {
        2.0 * mag
    } else if norm <= 5.0 {
        5.0 * mag
    } else {
        10.0 * mag
    }
}

fn fmt_tick(v: f64, step: f64) -> String {
    let decimals = f64::max(0.0, -step.dlog10().floor());
    fixed(v, decimals.min(6.0) as usize)
}

fn marker_svg(shape: MarkerShape, cx: f64, cy: f64, r: f64, color: &str) -> String {
    let (cxs, cys) = (num(cx), num(cy));
    match shape {
        MarkerShape::Circle => format!(
            "<circle cx=\"{cxs}\" cy=\"{cys}\" r=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.4\"/>",
            num(r)
        ),
        MarkerShape::Square => format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.4\"/>",
            num(cx - r),
            num(cy - r),
            num(2.0 * r),
            num(2.0 * r)
        ),
        MarkerShape::Triangle => format!(
            "<polygon points=\"{cxs},{} {},{} {},{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.4\"/>",
            num(cy - r),
            num(cx - r),
            num(cy + r),
            num(cx + r),
            num(cy + r)
        ),
        MarkerShape::Diamond => format!(
            "<polygon points=\"{cxs},{} {},{cys} {cxs},{} {},{cys}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.4\"/>",
            num(cy - r),
            num(cx + r),
            num(cy + r),
            num(cx - r)
        ),
    }
}

fn finite(p: &(f64, f64)) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

fn label_len(label: &str, style: ChartStyle) -> f64 {
    // JS `.length` counts UTF-16 code units.
    let s: String = if style == ChartStyle::LocalStripTags {
        let mut out = String::new();
        let mut depth = false;
        for c in label.chars() {
            if c == '<' {
                depth = true;
            }
            if !depth {
                out.push(c);
            }
            if c == '>' && depth {
                depth = false;
            }
        }
        out
    } else {
        label.to_string()
    };
    s.encode_utf16().count() as f64
}

fn js_max_len(it: impl Iterator<Item = f64>) -> f64 {
    it.fold(f64::NEG_INFINITY, f64::max)
}

fn line_chart(o: &LineChart) -> String {
    let shared = o.style == ChartStyle::Shared;
    let legend_series: Vec<&Series> = if shared {
        o.series.iter().filter(|s| !s.label.is_empty()).collect()
    } else {
        o.series.iter().collect()
    };
    let raw_w = js_max_len(legend_series.iter().map(|s| label_len(&s.label, o.style))) * 6.4 + 44.0;
    let legend_w = if shared { raw_w.ceil() } else { raw_w };
    let outside = o.legend == Legend::OutsideRight;
    let w = 680.0 + if outside { legend_w + 12.0 } else { 0.0 };
    let h = 430.0;
    let (ml, mr, mt, mb) = (
        76.0,
        24.0 + if outside { legend_w + 12.0 } else { 0.0 },
        46.0,
        58.0,
    );
    let pw = w - ml - mr;
    let ph = h - mt - mb;

    let all: Vec<(f64, f64)> = o
        .series
        .iter()
        .flat_map(|s| s.pts.iter().copied())
        .filter(finite)
        .collect();
    let x_min = o
        .x_range
        .map(|r| r.0)
        .unwrap_or_else(|| all.iter().map(|p| p.0).fold(f64::INFINITY, f64::min));
    let mut x_max = o
        .x_range
        .map(|r| r.1)
        .unwrap_or_else(|| all.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max));
    let mut y_min = all.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let mut y_max = all.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    if let Some((lo, hi)) = o.y_range {
        y_min = lo;
        y_max = hi;
    } else {
        let span = y_max - y_min;
        let y_pad = o.y_pad.unwrap_or(0.06) * if span != 0.0 { span } else { 1.0 };
        y_min -= y_pad;
        y_max += y_pad;
    }
    if x_max == x_min {
        x_max = x_min + 1.0;
    }

    let sx = |x: f64| ml + ((x - x_min) / (x_max - x_min)) * pw;
    let sy = |y: f64| mt + ph - ((y - y_min) / (y_max - y_min)) * ph;

    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" font-family=\"Helvetica, Arial, sans-serif\">",
        num(w), num(h), num(w), num(h)
    ));
    parts.push(format!(
        "<rect width=\"{}\" height=\"{}\" fill=\"white\"/>",
        num(w),
        num(h)
    ));
    parts.push(format!(
        "<text x=\"{}\" y=\"24\" text-anchor=\"middle\" font-size=\"15\" font-weight=\"bold\">{}</text>",
        num(w / 2.0),
        o.title
    ));

    let x_step = nice_step(x_max - x_min, 6.0);
    let y_step = nice_step(y_max - y_min, 6.0);
    let mut v = (x_min / x_step).ceil() * x_step;
    while v <= x_max + 1e-9 {
        let x = sx(v);
        parts.push(format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#e0e0e0\" stroke-width=\"1\"/>",
            num(x),
            num(mt),
            num(x),
            num(mt + ph)
        ));
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\">{}</text>",
            num(x),
            num(mt + ph + 18.0),
            fmt_tick(v, x_step)
        ));
        v += x_step;
    }
    let mut v = (y_min / y_step).ceil() * y_step;
    while v <= y_max + 1e-9 {
        let y = sy(v);
        parts.push(format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#e0e0e0\" stroke-width=\"1\"/>",
            num(ml),
            num(y),
            num(ml + pw),
            num(y)
        ));
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"end\" font-size=\"11\">{}</text>",
            num(ml - 8.0),
            num(y + 4.0),
            fmt_tick(v, y_step)
        ));
        v += y_step;
    }
    parts.push(format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#333\" stroke-width=\"1.2\"/>",
        num(ml), num(mt), num(pw), num(ph)
    ));
    parts.push(format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12.5\">{}</text>",
        num(ml + pw / 2.0),
        num(h - 14.0),
        o.x_label
    ));
    parts.push(format!(
        "<text x=\"20\" y=\"{}\" text-anchor=\"middle\" font-size=\"12.5\" transform=\"rotate(-90 20 {})\">{}</text>",
        num(mt + ph / 2.0),
        num(mt + ph / 2.0),
        o.y_label
    ));

    for s in &o.series {
        if s.mode != Mode::Markers {
            let mut cmds: Vec<String> = Vec::new();
            for (i, p) in s.pts.iter().enumerate() {
                if finite(p) {
                    let cmd = if i == 0 || !finite(&s.pts[i - 1]) {
                        "M"
                    } else {
                        "L"
                    };
                    cmds.push(format!("{cmd}{},{}", fixed(sx(p.0), 1), fixed(sy(p.1), 1)));
                }
            }
            if !cmds.is_empty() {
                let dash = s
                    .dash
                    .map(|d| format!(" stroke-dasharray=\"{d}\""))
                    .unwrap_or_default();
                parts.push(format!(
                    "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.8\"{dash}/>",
                    cmds.join(" "),
                    s.color
                ));
            }
        }
        if s.mode != Mode::Line {
            for p in s.pts.iter().filter(|p| finite(p)) {
                parts.push(marker_svg(
                    s.marker.unwrap_or(MarkerShape::Circle),
                    sx(p.0),
                    sy(p.1),
                    3.4,
                    s.color,
                ));
            }
        }
    }

    let legend_h = legend_series.len() as f64 * 18.0 + 10.0;
    let pad = 8.0;
    let pos = o.legend;
    let left = matches!(
        pos,
        Legend::TopLeft | Legend::BottomLeft | Legend::CenterLeft
    );
    let top = matches!(pos, Legend::TopLeft | Legend::TopRight);
    let center = matches!(pos, Legend::CenterLeft | Legend::CenterRight);
    let lx = if outside {
        ml + pw + 12.0
    } else if left {
        ml + pad
    } else {
        ml + pw - legend_w - pad
    };
    let ly = if outside || top {
        mt + pad
    } else if center {
        mt + (ph - legend_h) / 2.0
    } else {
        mt + ph - legend_h - pad
    };
    parts.push(format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"white\" fill-opacity=\"0.88\" stroke=\"#999\" stroke-width=\"0.8\"/>",
        num(lx), num(ly), num(legend_w), num(legend_h)
    ));
    for (i, s) in legend_series.iter().enumerate() {
        let yy = ly + 14.0 + i as f64 * 18.0;
        let dash = s
            .dash
            .map(|d| format!(" stroke-dasharray=\"{d}\""))
            .unwrap_or_default();
        if s.mode != Mode::Markers {
            parts.push(format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"1.8\"{dash}/>",
                num(lx + 8.0), num(yy - 4.0), num(lx + 30.0), num(yy - 4.0), s.color
            ));
        }
        if s.mode != Mode::Line {
            parts.push(marker_svg(
                s.marker.unwrap_or(MarkerShape::Circle),
                lx + 19.0,
                yy - 4.0,
                3.4,
                s.color,
            ));
        }
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" font-size=\"11\">{}</text>",
            num(lx + 36.0),
            num(yy),
            s.label
        ));
    }
    parts.push("</svg>".into());
    parts.join("\n")
}

pub struct BarSeries {
    pub label: String,
    pub values: Vec<f64>,
    pub color: &'static str,
}

pub struct BarChart {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub categories: Vec<String>,
    pub series: Vec<BarSeries>,
    /// y-axis top as a multiple of the largest bar (room for the legend).
    pub headroom: Option<f64>,
    /// Legend in the top-right corner instead of the top-left (hydraulics).
    pub legend_right: bool,
    pub style: ChartStyle,
}

impl BarChart {
    pub fn new(
        title: &str,
        x_label: &str,
        y_label: &str,
        categories: Vec<String>,
        series: Vec<BarSeries>,
    ) -> Self {
        BarChart {
            title: title.into(),
            x_label: x_label.into(),
            y_label: y_label.into(),
            categories,
            series,
            headroom: None,
            legend_right: false,
            style: ChartStyle::Shared,
        }
    }
    pub fn render(&self) -> String {
        bar_chart(self)
    }
}

fn bar_chart(o: &BarChart) -> String {
    let (w, h) = (680.0, 430.0);
    let (ml, mr, mt, mb) = (76.0, 24.0, 46.0, 58.0);
    let pw = w - ml - mr;
    let ph = h - mt - mb;
    let y_max = o
        .series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .fold(f64::NEG_INFINITY, f64::max)
        * o.headroom.unwrap_or(1.12);
    let sy = |y: f64| mt + ph - (y / y_max) * ph;

    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" font-family=\"Helvetica, Arial, sans-serif\">",
        num(w), num(h), num(w), num(h)
    ));
    parts.push(format!(
        "<rect width=\"{}\" height=\"{}\" fill=\"white\"/>",
        num(w),
        num(h)
    ));
    parts.push(format!(
        "<text x=\"{}\" y=\"24\" text-anchor=\"middle\" font-size=\"15\" font-weight=\"bold\">{}</text>",
        num(w / 2.0),
        o.title
    ));

    let y_step = nice_step(y_max, 6.0);
    let mut v = 0.0;
    while v <= y_max + 1e-9 {
        let y = sy(v);
        parts.push(format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#e0e0e0\" stroke-width=\"1\"/>",
            num(ml),
            num(y),
            num(ml + pw),
            num(y)
        ));
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"end\" font-size=\"11\">{}</text>",
            num(ml - 8.0),
            num(y + 4.0),
            fmt_tick(v, y_step)
        ));
        v += y_step;
    }

    let n_cat = o.categories.len() as f64;
    let n_ser = o.series.len() as f64;
    let slot = pw / n_cat;
    let bar_w = (slot * 0.62) / n_ser;
    for (ci, cat) in o.categories.iter().enumerate() {
        let cx = ml + slot * (ci as f64 + 0.5);
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\">{}</text>",
            num(cx),
            num(mt + ph + 18.0),
            cat
        ));
        for (si, s) in o.series.iter().enumerate() {
            let x = cx - (n_ser * bar_w) / 2.0 + si as f64 * bar_w;
            let y = sy(s.values[ci]);
            parts.push(format!(
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" fill-opacity=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>",
                fixed(x, 1),
                fixed(y, 1),
                fixed(bar_w - 2.0, 1),
                fixed(mt + ph - y, 1),
                s.color,
                if si == 0 { "0.45" } else { "0.85" },
                s.color
            ));
        }
    }

    parts.push(format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#333\" stroke-width=\"1.2\"/>",
        num(ml), num(mt), num(pw), num(ph)
    ));
    parts.push(format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12.5\">{}</text>",
        num(ml + pw / 2.0),
        num(h - 14.0),
        o.x_label
    ));
    parts.push(format!(
        "<text x=\"20\" y=\"{}\" text-anchor=\"middle\" font-size=\"12.5\" transform=\"rotate(-90 20 {})\">{}</text>",
        num(mt + ph / 2.0),
        num(mt + ph / 2.0),
        o.y_label
    ));

    let legend_w = js_max_len(o.series.iter().map(|s| label_len(&s.label, o.style))) * 6.4 + 44.0;
    let legend_h = o.series.len() as f64 * 18.0 + 8.0;
    let lx = if o.legend_right {
        ml + pw - legend_w - 8.0
    } else {
        ml + 8.0
    };
    let ly = mt + 8.0;
    parts.push(format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"white\" fill-opacity=\"0.88\" stroke=\"#999\" stroke-width=\"0.8\"/>",
        num(lx), num(ly), num(legend_w), num(legend_h)
    ));
    for (i, s) in o.series.iter().enumerate() {
        let yy = ly + 16.0 + i as f64 * 18.0;
        parts.push(format!(
            "<rect x=\"{}\" y=\"{}\" width=\"22\" height=\"10\" fill=\"{}\" fill-opacity=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>",
            num(lx + 8.0),
            num(yy - 9.0),
            s.color,
            if i == 0 { "0.45" } else { "0.85" },
            s.color
        ));
        parts.push(format!(
            "<text x=\"{}\" y=\"{}\" font-size=\"11\">{}</text>",
            num(lx + 36.0),
            num(yy),
            s.label
        ));
    }
    parts.push("</svg>".into());
    parts.join("\n")
}

/// Colour palette of the reports (`C` in `report-charts.ts`).
pub mod colors {
    pub const REF: &str = "#000000";
    pub const BLUE: &str = "#1f5fa8";
    pub const RED: &str = "#c0392b";
    pub const GREEN: &str = "#1e8449";
    pub const ORANGE: &str = "#d68910";
    pub const GREY: &str = "#7f8c8d";
}
