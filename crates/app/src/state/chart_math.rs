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
