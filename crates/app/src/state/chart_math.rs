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

/// Okabe-Ito-ish series palette, tuned for the dark console.
pub const SERIES_PALETTE: [&str; 8] = [
    "#56b4e9", "#e69f00", "#7ac74f", "#cc79a7", "#f0e442", "#0072b2", "#d55e00", "#999999",
];

/// Stable series colour: the same series id lands on the same palette slot on
/// every chart (FNV-1a hash → index), so "tank" is the same colour everywhere.
pub fn series_color(id: &str) -> &'static str {
    SERIES_PALETTE[(fnv1a_u32(id) as usize) % SERIES_PALETTE.len()]
}

pub struct SeriesColorInput<'a> {
    pub id: &'a str,
    /// Series locked to another series' resolved colour (baseline / run overlays).
    pub match_color_of: Option<&'a str>,
}

/// Per-chart colour assignment: stable per series id ACROSS charts, but hash
/// collisions are resolved WITHIN a chart so two visible series never share a
/// colour (a deterministic forward walk through the palette).  Followers take
/// exactly their primary's resolved colour, so a dashed overlay is always bound
/// to its solid primary.
pub fn assign_series_colors(
    series: &[SeriesColorInput<'_>],
) -> std::collections::HashMap<String, &'static str> {
    let mut out = std::collections::HashMap::new();
    let mut used: Vec<&'static str> = Vec::new();
    for s in series.iter().filter(|s| s.match_color_of.is_none()) {
        let mut c = series_color(s.id);
        if used.contains(&c) {
            let start = SERIES_PALETTE.iter().position(|p| *p == c).unwrap_or(0);
            if let Some(found) = (1..SERIES_PALETTE.len())
                .map(|k| SERIES_PALETTE[(start + k) % SERIES_PALETTE.len()])
                .find(|cand| !used.contains(cand))
            {
                c = found;
            }
        }
        out.insert(s.id.to_string(), c);
        used.push(c);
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

/// Grid marks for a linear axis, in 1-2-5 steps.  `base_step` is the data span
/// of the minimum grid spacing (egui_plot's `GridInput::base_step_size`).
/// Labelled marks are `label_ratio` base steps apart or more; between them
/// lighter grid lines sit at a fifth (a quarter for a "2" step) of that.
/// Returns `(value, step_size)`; the step size of a labelled mark is its label
/// step, of a minor mark the minor step.  `egui_plot`'s own spacer works in
/// powers of ten only, which leaves a 14–27 K axis with a single label.
pub fn nice_grid_marks(min: f64, max: f64, base_step: f64, label_ratio: f64) -> Vec<(f64, f64)> {
    if !(min.is_finite() && max.is_finite() && base_step.is_finite())
        || max <= min
        || base_step <= 0.0
    {
        return Vec::new();
    }
    let major = nice_step_at_least(base_step * label_ratio);
    let mantissa = (major / 10f64.powf(major.log10().floor())).round();
    let minor = major / if mantissa == 2.0 { 4.0 } else { 5.0 };
    let first = (min / minor).ceil() as i64;
    let last = (max / minor).floor() as i64;
    // A degenerate span would ask for millions of marks.
    if last - first > 2000 {
        return Vec::new();
    }
    (first..=last)
        .map(|i| {
            let value = i as f64 * minor;
            let on_major = ((value / major).round() * major - value).abs() < minor * 1e-6;
            (value, if on_major { major } else { minor })
        })
        .collect()
}
