//! Series colours (the colour half of `chartMath.ts`; tick generation is
//! `egui_plot`'s job).

/// 32-bit FNV-1a over the UTF-16 code units (what the TypeScript hashed).
fn fnv1a_u32(text: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for unit in text.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// The series palette: the design system's categorical colours
/// (`state::colormap::CATEGORICAL`, Carbon's dark 14), in their order.
pub const SERIES_PALETTE: [&str; 14] = [
    "#8a3ffc", "#33b1ff", "#007d79", "#ff7eb6", "#fa4d56", "#fff1f1", "#6fdc8c", "#4589ff",
    "#d02670", "#d2a106", "#08bdba", "#bae6ff", "#ba4e00", "#d4bbff",
];

/// The order series take the palette in (indices into [`SERIES_PALETTE`]).
///
/// Carbon's order puts magenta-40 next to red-50 (slots 4 and 5: 0.133
/// apart in OKLab, the pink and red walls of a chilldown) and cyan-40 near
/// blue-50; this order keeps Carbon's first four and then takes the hues
/// furthest from them, so every prefix of five to eight is at least 0.176
/// apart for normal vision (Carbon: 0.105–0.133) and 0.072 under every
/// colour-vision deficiency (Carbon: 0.053).  red-10, Carbon's near-white,
/// is left out: white is the preview's colour ([`PREVIEW_COLOR`]), so a
/// previewed series never looks like a plotted one.
pub const SERIES_ORDER: [usize; 13] = [0, 1, 2, 3, 9, 12, 6, 11, 4, 7, 10, 13, 8];

/// The previewed series' colour (`label` white), dashed: it never reuses a
/// series colour.  `ui::tokens::color::PLOT_PREVIEW` is the same colour.
pub const PREVIEW_COLOR: &str = "#ffffff";

/// The `k`-th colour a chart assigns (wraps after 13).
pub fn series_color_at(k: usize) -> &'static str {
    SERIES_PALETTE[SERIES_ORDER[k % SERIES_ORDER.len()]]
}

/// A stable colour for a series id with no slot (a hash into the palette):
/// the fallback when nothing has registered the series.
pub fn series_color(id: &str) -> &'static str {
    series_color_at(fnv1a_u32(id) as usize)
}

/// What a series' colour belongs to: the ELEMENT of a channel series
/// (`node:tank`), so a node's pressure and temperature are one colour in
/// every view; any other series id is its own key.
pub fn series_element_key(id: &str) -> String {
    match crate::state::channels::parse_channel_key(id) {
        Some(c) => format!("{}:{}", c.entity.as_str(), c.id),
        None => id.to_string(),
    }
}

/// The session's palette slots: each element takes the next categorical
/// colour the first time any view plots it, and keeps it in every view
/// after (the dock, the Results tab, overlays).  So colours come in the
/// [`SERIES_ORDER`] (whose first eight stay apart under every CVD) and the same
/// element is the same colour everywhere.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesSlots {
    order: Vec<String>,
}

impl SeriesSlots {
    /// The slot of `element` (registered on first use).
    pub fn slot(&mut self, element: &str) -> usize {
        match self.order.iter().position(|e| e == element) {
            Some(i) => i,
            None => {
                self.order.push(element.to_string());
                self.order.len() - 1
            }
        }
    }
}

pub struct SeriesColorInput<'a> {
    pub id: &'a str,
    /// Series locked to another series' resolved colour (baseline / run overlays).
    pub match_color_of: Option<&'a str>,
}

/// Per-chart colour assignment in [`SERIES_ORDER`] (first series, first
/// colour), with no session registry: see [`assign_series_colors_in`].
pub fn assign_series_colors(
    series: &[SeriesColorInput<'_>],
) -> std::collections::HashMap<String, &'static str> {
    assign_series_colors_in(series, &mut SeriesSlots::default())
}

/// Per-chart colour assignment through the session's `slots`: each series
/// takes its element's slot (stable across charts); when two DIFFERENT
/// elements of one chart land on the same colour (more than 14 registered),
/// the later walks forward through the palette, so two visible elements
/// never share a colour while a palette slot is free.  Series of one element
/// share its colour.  Followers take exactly their primary's resolved colour,
/// so a dashed overlay is always bound to its solid primary.
pub fn assign_series_colors_in(
    series: &[SeriesColorInput<'_>],
    slots: &mut SeriesSlots,
) -> std::collections::HashMap<String, &'static str> {
    let mut out = std::collections::HashMap::new();
    // colour → the element that holds it in this chart
    let mut used: Vec<(&'static str, String)> = Vec::new();
    let n = SERIES_ORDER.len();
    for s in series.iter().filter(|s| s.match_color_of.is_none()) {
        let element = series_element_key(s.id);
        if let Some((c, _)) = used.iter().find(|(_, e)| *e == element) {
            out.insert(s.id.to_string(), *c);
            continue;
        }
        let start = slots.slot(&element) % n;
        let c = (0..n)
            .map(|k| series_color_at(start + k))
            .find(|cand| !used.iter().any(|(u, _)| u == cand))
            .unwrap_or(series_color_at(start));
        out.insert(s.id.to_string(), c);
        used.push((c, element));
    }
    for s in series {
        if let Some(m) = s.match_color_of {
            let c = out.get(m).copied().unwrap_or_else(|| series_color(s.id));
            out.insert(s.id.to_string(), c);
        }
    }
    out
}

/// `#rrggbb` → `[r, g, b]`.
pub fn hex_rgb(hex: &str) -> [u8; 3] {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x999999);
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}

// ── plot presentation helpers ───────────────────────────────────────────────

/// Split an axis label of the form `Pressure (kPa)` into its name and unit.
/// A label without a trailing parenthesised unit comes back whole.
pub fn split_unit(label: &str) -> (&str, Option<&str>) {
    if let Some(stripped) = label.strip_suffix(')')
        && let Some(open) = stripped.rfind(" (")
    {
        return (&stripped[..open], Some(&stripped[open + 2..]));
    }
    (label, None)
}

/// A log axis needs strictly positive data: log10 of the series, with every
/// non-positive or non-finite sample becoming NaN (a gap in the line, never a
/// fabricated point).
pub fn log10_values(values: &[f64]) -> Vec<f64> {
    values
        .iter()
        .map(|v| {
            if v.is_finite() && *v > 0.0 {
                v.log10()
            } else {
                f64::NAN
            }
        })
        .collect()
}

/// Whether a log axis is meaningful for these series: at least one sample is
/// positive and none is negative (a quantity that changes sign, like a heat
/// rate or a mass flow, has no logarithm).
pub fn log_scale_allowed<'a>(series: impl IntoIterator<Item = &'a [f64]>) -> bool {
    let mut any_positive = false;
    for v in series.into_iter().flat_map(|s| s.iter()) {
        if v.is_finite() && *v < 0.0 {
            return false;
        }
        any_positive |= v.is_finite() && *v > 0.0;
    }
    any_positive
}

/// Grid marks of a log10 axis between `min` and `max` (both log10 values):
/// `(log10 position, is_decade)` for the decades and, when the span is under
/// three decades, the 2× and 5× steps between them.
pub fn log_grid_marks(min: f64, max: f64) -> Vec<(f64, bool)> {
    if !(min.is_finite() && max.is_finite()) || max < min {
        return Vec::new();
    }
    let span = max - min;
    let first = min.floor() as i64;
    let last = max.ceil() as i64;
    // More than a hundred decades is not a plot anyone can read; cap the walk.
    if last - first > 100 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for d in first..=last {
        out.push((d as f64, true));
        if span < 3.0 {
            for m in [2.0_f64, 5.0] {
                out.push((d as f64 + m.log10(), false));
            }
        }
    }
    out.retain(|(v, _)| *v >= min - 1e-9 && *v <= max + 1e-9);
    out
}

/// Default height of one stacked chart: the stack fills about 60 % of the
/// window, but each chart stays readable (150–340 px) and a lone chart may be
/// taller than one of a stack.
pub fn default_plot_height(window_height: f32, groups: usize) -> f32 {
    let n = groups.max(1) as f32;
    let share = window_height * 0.6 / n;
    let ceiling = if groups <= 1 { 380.0 } else { 280.0 };
    share.clamp(150.0, ceiling)
}

/// The smallest 1-2-5 × 10ⁿ step that is at least `target`.
pub fn nice_step_at_least(target: f64) -> f64 {
    if !(target.is_finite() && target > 0.0) {
        return 1.0;
    }
    let exp = target.log10().floor();
    let base = 10f64.powf(exp);
    // The tolerance absorbs the rounding of `log10` on exact powers of ten.
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * base)
        .find(|s| *s >= target * (1.0 - 1e-9))
        .unwrap_or(10.0 * base)
}

/// Decimals a tick label needs for labels spaced `step` apart (1-2-5 steps):
/// `0.5` needs one, `2` none, `0.05` two.
pub fn tick_decimals(step: f64) -> usize {
    if !(step.is_finite() && step > 0.0) {
        return 0;
    }
    (-step.log10().floor()).max(0.0) as usize
}

/// The text of a tick label at `value` on an axis stepped by `step`: the
/// decimals the step needs (egui_plot's default rounds a 0.5 step to a
/// whole number), four significant figures past a million.
pub fn tick_text(value: f64, step: f64) -> String {
    if value.abs() >= 1e6 {
        return super::format::format_sig(value, 4);
    }
    let v = if value == 0.0 { 0.0 } else { value };
    format!("{:.*}", tick_decimals(step), v)
}

/// How an axis spaces its ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickSpacing {
    /// The fewest points between two ticks.
    pub min_px: f64,
    /// The width of one digit of the tick font, for an axis whose labels sit
    /// side by side (x); 0 for one whose labels are stacked (y).
    pub char_px: f64,
    /// The clear space kept between two labels side by side.
    pub gap_px: f64,
}

/// The ticks of a linear axis showing `[lo, hi]` over `px` points: the
/// smallest 1-2-5 step whose ticks are at least `min_px` apart and, for side
/// by side labels, whose widest label plus `gap_px` fits between two ticks
/// (so labels never touch, at any width).  The grid draws a line at exactly
/// these ticks and nothing between them.  Returns the step and the ticks
/// inside `[lo, hi]`; nothing for an empty or degenerate axis.
pub fn axis_ticks(lo: f64, hi: f64, px: f64, sp: TickSpacing) -> (f64, Vec<f64>) {
    let span = hi - lo;
    if !(lo.is_finite() && hi.is_finite() && px.is_finite()) || span <= 0.0 || px <= 0.0 {
        return (0.0, Vec::new());
    }
    let per_px = px / span;
    let mut step = nice_step_at_least(sp.min_px.max(1.0) / per_px);
    // Each pass moves one 1-2-5 step up; labels widen by at most a few
    // digits, so a handful of passes always settles.
    for _ in 0..12 {
        let label_px = if sp.char_px > 0.0 {
            let first = (lo / step).ceil() * step;
            let last = (hi / step).floor() * step;
            let chars = [first, last, lo, hi]
                .iter()
                .map(|v| tick_text((*v / step).round() * step, step).chars().count())
                .max()
                .unwrap_or(1);
            chars as f64 * sp.char_px + sp.gap_px
        } else {
            0.0
        };
        if step * per_px >= sp.min_px.max(label_px) {
            break;
        }
        step = nice_step_at_least(step * (1.0 + 1e-6));
    }
    let first = (lo / step - 1e-9).ceil() as i64;
    let last = (hi / step + 1e-9).floor() as i64;
    if last < first || last - first > 1000 {
        return (step, Vec::new());
    }
    (step, (first..=last).map(|i| i as f64 * step).collect())
}
