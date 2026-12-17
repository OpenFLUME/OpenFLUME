//! Colour arithmetic for the colour-vision tests: OKLab (Ottosson 2020)
//! and CVD simulation by Machado, Oliveira & Fernandes (2009), severity
//! 1.0, applied in linear sRGB.
#![allow(clippy::disallowed_methods)]

use egui::Color32;

pub fn lin(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn unlin(v: f64) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let c = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

/// OKLab (Ottosson 2020) of an sRGB colour.
pub fn oklab(c: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(lin);
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

pub fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

pub fn dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (p, q) = (oklab(a), oklab(b));
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
}

/// Machado, Oliveira & Fernandes (2009), severity 1.0.
pub const CVD: [(&str, [[f64; 3]; 3]); 3] = [
    (
        "protanopia",
        [
            [0.152_286, 1.052_583, -0.204_868],
            [0.114_503, 0.786_281, 0.099_216],
            [-0.003_882, -0.048_116, 1.051_998],
        ],
    ),
    (
        "deuteranopia",
        [
            [0.367_322, 0.860_646, -0.227_968],
            [0.280_085, 0.672_501, 0.047_413],
            [-0.011_820, 0.042_940, 0.968_881],
        ],
    ),
    (
        "tritanopia",
        [
            [1.255_528, -0.076_749, -0.178_779],
            [-0.078_411, 0.930_809, 0.147_602],
            [0.004_733, 0.691_367, 0.303_900],
        ],
    ),
];

pub fn simulate(c: [u8; 3], m: &[[f64; 3]; 3]) -> [u8; 3] {
    let v = c.map(lin);
    [0, 1, 2].map(|i| unlin(m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2]))
}

pub fn views() -> Vec<(&'static str, Option<[[f64; 3]; 3]>)> {
    std::iter::once(("normal", None))
        .chain(CVD.iter().map(|(n, m)| (*n, Some(*m))))
        .collect()
}
