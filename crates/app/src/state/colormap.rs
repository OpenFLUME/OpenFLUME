//! The colour maps of colour-by-result, per quantity (see
//! `docs/dev/design-system.md`, "Colour maps").
//!
//! The tables live here, not in `ui::tokens`, because the canvas fill is
//! computed headless (`state::color_data`, tested without egui);
//! `ui::tokens::colormap` re-exports them as `egui::Color32`.  They are the
//! only colour data outside the tokens module.
//!
//! Each map is 33 stops resampled by `tools/design-tokens.py` from its
//! published data (sRGB, linear interpolation between stops):
//!
//! * [`ColorMap::Magnitude`]: viridis over t ∈ [0.15, 1] (van der Walt &
//!   Smith, matplotlib `_cm_listed.py`, CC0).  The darkest 15 % is cut so the
//!   low end stays visible on the dark canvas.
//! * [`ColorMap::Temperature`]: Moreland's smooth cool-warm diverging map
//!   (K. Moreland, "Diverging Color Maps for Scientific Visualization", 2009;
//!   computed in Msh space from the paper's endpoints): blue reads as cold.
//! * [`ColorMap::Quality`]: magma over t ∈ [0.25, 0.98] (CC0, as viridis).
//!
//! Out-of-range values keep the end colours: [`ColorMap::sample`] clamps.

use crate::state::channels::ChannelField;
use crate::state::color_data::Rgb;

/// Carbon charts' 14-colour dark-theme categorical palette, in its order
/// (`@carbon/charts` 1.27.28 `$dark-theme-colors` '14'): the plot series'
/// colours.  `ui::tokens::colormap::CATEGORICAL` is this table as
/// `egui::Color32`; series take it in `chart_math::SERIES_ORDER`, whose
/// first eight stay apart under every colour-vision
/// deficiency (`tests/design_tokens.rs`).
pub const CATEGORICAL: [(&str, u32); 14] = [
    ("purple-60", 0x8a3ffc),
    ("cyan-40", 0x33b1ff),
    ("teal-60", 0x007d79),
    ("magenta-40", 0xff7eb6),
    ("red-50", 0xfa4d56),
    ("red-10", 0xfff1f1),
    ("green-30", 0x6fdc8c),
    ("blue-50", 0x4589ff),
    ("magenta-60", 0xd02670),
    ("yellow-40", 0xd2a106),
    ("teal-40", 0x08bdba),
    ("cyan-20", 0xbae6ff),
    ("orange-60", 0xba4e00),
    ("purple-30", 0xd4bbff),
];

/// A colour map for one family of quantities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorMap {
    /// Sequential, perceptually uniform: pressure, mass flow, ΔP and other
    /// magnitudes.
    Magnitude,
    /// Diverging cold → warm: temperature.
    Temperature,
    /// Sequential, distinct from [`ColorMap::Magnitude`]: vapour quality 0–1.
    Quality,
}

impl ColorMap {
    pub const ALL: [ColorMap; 3] = [
        ColorMap::Magnitude,
        ColorMap::Temperature,
        ColorMap::Quality,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ColorMap::Magnitude => "magnitude",
            ColorMap::Temperature => "temperature",
            ColorMap::Quality => "quality",
        }
    }

    /// The map a quantity is drawn with.
    pub fn for_field(field: ChannelField) -> ColorMap {
        match field {
            ChannelField::Temperature => ColorMap::Temperature,
            ChannelField::Quality => ColorMap::Quality,
            _ => ColorMap::Magnitude,
        }
    }

    /// The 33 stops, low to high.
    pub fn stops(self) -> &'static [Rgb; 33] {
        match self {
            ColorMap::Magnitude => &MAGNITUDE,
            ColorMap::Temperature => &TEMPERATURE,
            ColorMap::Quality => &QUALITY,
        }
    }

    /// The colour at `t` ∈ [0, 1] (clamped, so out-of-range values keep the
    /// end colours; NaN reads as the low end).
    pub fn sample(self, t: f64) -> Rgb {
        let stops = self.stops();
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        let x = t * (stops.len() - 1) as f64;
        let i = (x.floor() as usize).min(stops.len() - 2);
        let f = x - i as f64;
        let (a, b) = (stops[i], stops[i + 1]);
        let ch = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * f).round() as u8;
        Rgb(ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
    }
}

const MAGNITUDE: [Rgb; 33] = [
    Rgb(0x46, 0x34, 0x80),
    Rgb(0x43, 0x3d, 0x84),
    Rgb(0x40, 0x45, 0x87),
    Rgb(0x3d, 0x4c, 0x8a),
    Rgb(0x3a, 0x54, 0x8b),
    Rgb(0x37, 0x5b, 0x8d),
    Rgb(0x33, 0x62, 0x8d),
    Rgb(0x30, 0x68, 0x8e),
    Rgb(0x2d, 0x6f, 0x8e),
    Rgb(0x2b, 0x75, 0x8e),
    Rgb(0x28, 0x7c, 0x8e),
    Rgb(0x26, 0x82, 0x8e),
    Rgb(0x23, 0x89, 0x8e),
    Rgb(0x21, 0x8f, 0x8d),
    Rgb(0x1f, 0x95, 0x8b),
    Rgb(0x1e, 0x9c, 0x89),
    Rgb(0x1f, 0xa2, 0x87),
    Rgb(0x23, 0xa8, 0x84),
    Rgb(0x28, 0xaf, 0x80),
    Rgb(0x31, 0xb5, 0x7b),
    Rgb(0x3b, 0xba, 0x75),
    Rgb(0x47, 0xc0, 0x6f),
    Rgb(0x54, 0xc6, 0x67),
    Rgb(0x63, 0xcb, 0x5f),
    Rgb(0x72, 0xcf, 0x56),
    Rgb(0x83, 0xd4, 0x4c),
    Rgb(0x94, 0xd8, 0x41),
    Rgb(0xa5, 0xdb, 0x35),
    Rgb(0xb7, 0xde, 0x2a),
    Rgb(0xca, 0xe0, 0x1f),
    Rgb(0xdb, 0xe3, 0x19),
    Rgb(0xed, 0xe5, 0x1b),
    Rgb(0xfd, 0xe7, 0x25),
];

const TEMPERATURE: [Rgb; 33] = [
    Rgb(0x3b, 0x4c, 0xc0),
    Rgb(0x44, 0x5a, 0xcc),
    Rgb(0x4e, 0x68, 0xd7),
    Rgb(0x58, 0x75, 0xe1),
    Rgb(0x62, 0x82, 0xea),
    Rgb(0x6c, 0x8e, 0xf1),
    Rgb(0x77, 0x9a, 0xf7),
    Rgb(0x82, 0xa5, 0xfb),
    Rgb(0x8d, 0xb0, 0xfe),
    Rgb(0x98, 0xb9, 0xff),
    Rgb(0xa3, 0xc2, 0xfe),
    Rgb(0xae, 0xc9, 0xfd),
    Rgb(0xb8, 0xd0, 0xf9),
    Rgb(0xc2, 0xd5, 0xf4),
    Rgb(0xcc, 0xd9, 0xee),
    Rgb(0xd5, 0xdb, 0xe6),
    Rgb(0xdd, 0xdd, 0xdd),
    Rgb(0xe5, 0xd8, 0xd1),
    Rgb(0xec, 0xd3, 0xc6),
    Rgb(0xf1, 0xcc, 0xb9),
    Rgb(0xf5, 0xc4, 0xad),
    Rgb(0xf7, 0xbb, 0xa0),
    Rgb(0xf7, 0xb1, 0x94),
    Rgb(0xf7, 0xa6, 0x87),
    Rgb(0xf4, 0x9a, 0x7b),
    Rgb(0xf1, 0x8d, 0x6f),
    Rgb(0xec, 0x7f, 0x63),
    Rgb(0xe5, 0x70, 0x57),
    Rgb(0xde, 0x61, 0x4c),
    Rgb(0xd5, 0x50, 0x42),
    Rgb(0xcb, 0x3e, 0x38),
    Rgb(0xc0, 0x28, 0x2f),
    Rgb(0xb4, 0x04, 0x26),
];

const QUALITY: [Rgb; 33] = [
    Rgb(0x50, 0x12, 0x7c),
    Rgb(0x5a, 0x16, 0x7e),
    Rgb(0x63, 0x19, 0x80),
    Rgb(0x6c, 0x1d, 0x81),
    Rgb(0x75, 0x21, 0x81),
    Rgb(0x7e, 0x24, 0x82),
    Rgb(0x87, 0x27, 0x81),
    Rgb(0x90, 0x2a, 0x81),
    Rgb(0x9a, 0x2d, 0x80),
    Rgb(0xa3, 0x30, 0x7e),
    Rgb(0xad, 0x34, 0x7c),
    Rgb(0xb6, 0x37, 0x79),
    Rgb(0xc0, 0x3a, 0x76),
    Rgb(0xc9, 0x3e, 0x73),
    Rgb(0xd2, 0x42, 0x6e),
    Rgb(0xdb, 0x47, 0x6a),
    Rgb(0xe3, 0x4e, 0x65),
    Rgb(0xea, 0x55, 0x61),
    Rgb(0xef, 0x5e, 0x5e),
    Rgb(0xf4, 0x68, 0x5c),
    Rgb(0xf7, 0x72, 0x5c),
    Rgb(0xfa, 0x7d, 0x5e),
    Rgb(0xfc, 0x88, 0x61),
    Rgb(0xfd, 0x93, 0x66),
    Rgb(0xfe, 0x9e, 0x6c),
    Rgb(0xfe, 0xa9, 0x73),
    Rgb(0xfe, 0xb4, 0x7b),
    Rgb(0xfe, 0xbe, 0x84),
    Rgb(0xfe, 0xc9, 0x8d),
    Rgb(0xfe, 0xd4, 0x96),
    Rgb(0xfd, 0xde, 0xa0),
    Rgb(0xfd, 0xe9, 0xab),
    Rgb(0xfc, 0xf4, 0xb5),
];
