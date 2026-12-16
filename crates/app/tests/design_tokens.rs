//! The design tokens keep their promises (docs/dev/design-system.md): the
//! surface levels climb in lightness, WCAG contrast of the label, fill,
//! accent and focus roles on every level, the
//! accent scale's derivation, the colour maps' lightness and colour-vision
//! deficiency (CVD) behaviour, the categorical palette under CVD, the fonts
//! and their glyph coverage, and a specimen free of ID clashes.
//!
//! References: WCAG 2.2 §1.4.3 (text ≥ 4.5:1, large text ≥ 3:1) and §1.4.11
//! (UI components and focus indicators ≥ 3:1); CVD by Machado, Oliveira &
//! Fernandes (2009), severity 1.0, applied in linear sRGB; lightness is
//! OKLab L (Ottosson 2020).

// The checks build reference colours and probe fonts below the tokens.
#![allow(clippy::disallowed_methods)]

use egui::Color32;
use egui_kittest::Harness;
use openflume_app::state::colormap::ColorMap;
use openflume_app::ui::specimen::{Page, SpecimenApp};
use openflume_app::ui::tokens::elevation::Level;
use openflume_app::ui::tokens::metrics::{contrast, luminance, over};
use openflume_app::ui::tokens::{accent, color, colormap, font, size, space};

/// The four surface levels, in elevation order (`color::SURFACES`).
const SURFACES: [(&str, Color32); 4] = color::SURFACES;

fn assert_contrast(name: &str, fg: Color32, bg_name: &str, bg: Color32, min: f64) {
    let c = contrast(fg, bg);
    assert!(
        c >= min,
        "{name} on {bg_name}: {c:.2}:1 < {min}:1 (WCAG 2.2)"
    );
}

/// `fill` (often a translucent iOS fill) as it shows on `surface`.
fn on(fill: Color32, surface: Color32) -> Color32 {
    over(fill, surface)
}

// ── surfaces ────────────────────────────────────────────────────────────

/// iOS's dark mode makes what is higher lighter: each surface level is
/// strictly lighter than the one below, and the six elevation levels never
/// get darker, their shadows never smaller and their edge light never
/// dimmer as they climb.
#[test]
fn every_surface_level_is_strictly_lighter_than_the_one_below() {
    for pair in SURFACES.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        assert!(
            luminance(cb) > luminance(ca),
            "{b} must be lighter than {a}"
        );
    }
    let alpha = |c: Color32| c.to_srgba_unmultiplied()[3];
    for pair in Level::ALL.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        assert!(
            luminance(hi.fill()) >= luminance(lo.fill()),
            "{hi:?} is not darker than {lo:?}"
        );
        assert!(hi.shadow().blur >= lo.shadow().blur, "{hi:?} blur");
        assert!(
            hi.shadow().offset[1] >= lo.shadow().offset[1],
            "{hi:?} offset"
        );
        assert!(
            alpha(hi.top_light()) >= alpha(lo.top_light()),
            "{hi:?} light"
        );
        assert!(alpha(hi.rim()) >= alpha(lo.rim()), "{hi:?} rim");
    }
    // Each fill tier is a different surface, and a popover reads above a
    // modal it opens from.
    assert!(luminance(Level::Popover.fill()) > luminance(Level::Modal.fill()));
    assert!(luminance(Level::Floating.fill()) > luminance(Level::Docked.fill()));
    assert!(luminance(Level::Docked.fill()) > luminance(Level::Base.fill()));
}

// ── contrast ────────────────────────────────────────────────────────────

#[test]
fn label_roles_reach_4_5_to_1_on_every_surface_level() {
    for (n, fg) in [
        ("label (text-primary)", color::TEXT_PRIMARY),
        ("secondaryLabel (text-secondary)", color::TEXT_SECONDARY),
        ("text-helper", color::TEXT_HELPER),
        ("link-primary", color::LINK_PRIMARY),
        ("link-primary-hover", color::LINK_PRIMARY_HOVER),
        ("icon-secondary", color::ICON_SECONDARY),
    ] {
        for (bn, bg) in SURFACES {
            assert_contrast(n, fg, bn, bg, 4.5);
        }
    }
}

/// `TEXT_ERROR`, the accessible red, is the step for every level up to
/// dialogs (≥ 4.5:1); the popover level takes a lighter step
/// (`Level::error_text`, checked below).
#[test]
fn error_text_reaches_4_5_to_1_up_to_dialogs_and_3_to_1_in_menus() {
    for (bn, bg) in &SURFACES[..3] {
        assert_contrast("text-error", color::TEXT_ERROR, bn, *bg, 4.5);
        assert_contrast("danger text", color::BUTTON_DANGER_TEXT, bn, *bg, 4.5);
    }
    assert_contrast(
        "text-error",
        color::TEXT_ERROR,
        "layer-03",
        color::LAYER_03,
        3.0,
    );
}

/// Disabled and "no effect" content drops a label level: `tertiaryLabel`
/// is visibly dimmer than `secondaryLabel` (WCAG exempts disabled text)
/// but still above the surface.
#[test]
fn disabled_text_drops_a_level_and_stays_visible() {
    for (bn, bg) in SURFACES {
        let (sec, dis) = (
            contrast(color::TEXT_SECONDARY, bg),
            contrast(color::TEXT_DISABLED, bg),
        );
        assert!(
            dis < sec - 1.5,
            "{bn}: disabled {dis:.2} vs secondary {sec:.2}"
        );
        assert!(dis >= 2.0, "{bn}: disabled text {dis:.2}:1");
    }
}

#[test]
fn text_on_filled_controls_reaches_4_5_to_1_on_every_level() {
    for (bn, surface) in SURFACES {
        for (n, fg, fill) in [
            ("on primary", color::TEXT_ON_COLOR, color::BUTTON_PRIMARY),
            (
                "on primary hover",
                color::TEXT_ON_COLOR,
                color::BUTTON_PRIMARY_HOVER,
            ),
            (
                "on primary active",
                color::TEXT_ON_COLOR,
                color::BUTTON_PRIMARY_ACTIVE,
            ),
            ("on secondary", color::TEXT_PRIMARY, color::BUTTON_SECONDARY),
            (
                "on secondary hover",
                color::TEXT_PRIMARY,
                color::BUTTON_SECONDARY_HOVER,
            ),
            ("in a field", color::TEXT_PRIMARY, color::FIELD),
            ("on highlight", color::TEXT_ON_HIGHLIGHT, color::HIGHLIGHT),
            (
                "primary on highlight",
                color::TEXT_PRIMARY,
                color::HIGHLIGHT,
            ),
            ("tag gray", color::TAG_GRAY_TEXT, color::TAG_GRAY_BG),
            ("tag accent", color::TAG_ACCENT_TEXT, color::TAG_ACCENT_BG),
            (
                "on a hovered row",
                color::TEXT_PRIMARY,
                color::LAYER_HOVER_01,
            ),
            ("on danger", color::TEXT_ON_COLOR, color::BUTTON_DANGER),
            (
                "on danger hover",
                color::TEXT_ON_COLOR,
                color::BUTTON_DANGER_HOVER,
            ),
        ] {
            assert_contrast(n, fg, bn, on(fill, surface), 4.5);
        }
    }
    // Tinted (red, green) tags sit on pages and docks (run states, the
    // results history).
    for (bn, surface) in &SURFACES[..2] {
        for (n, fg, fill) in [
            ("tag green", color::TAG_GREEN_TEXT, color::TAG_GREEN_BG),
            ("tag red", color::TAG_RED_TEXT, color::TAG_RED_BG),
        ] {
            assert_contrast(n, fg, bn, on(fill, *surface), 4.5);
        }
    }
    // Units and helper text inside a field, where forms live (pages, docks).
    for (bn, surface) in &SURFACES[..2] {
        assert_contrast(
            "unit in a field",
            color::TEXT_SECONDARY,
            bn,
            on(color::FIELD, *surface),
            4.5,
        );
    }
}

#[test]
fn accent_focus_and_status_reach_3_to_1_everywhere() {
    for (bn, bg) in SURFACES {
        assert_contrast("heading", color::TEXT_PRIMARY, bn, bg, 3.0);
        assert_contrast("focus ring", color::FOCUS, bn, bg, 3.0);
        assert_contrast("interactive", color::INTERACTIVE, bn, bg, 3.0);
        assert_contrast("canvas selection", color::SELECTION, bn, bg, 3.0);
        assert_contrast("checkbox edge", color::BORDER_STRONG_01, bn, bg, 3.0);
        for (n, c) in [
            ("support-error", color::SUPPORT_ERROR),
            ("support-warning", color::SUPPORT_WARNING),
            ("support-success", color::SUPPORT_SUCCESS),
            ("support-caution", color::SUPPORT_CAUTION),
            ("support-info", color::SUPPORT_INFO),
        ] {
            assert_contrast(n, c, bn, bg, 3.0);
        }
    }
    // the ring also reads on a selected row and around a primary button
    assert_contrast(
        "focus ring",
        color::FOCUS,
        "highlight",
        color::HIGHLIGHT,
        3.0,
    );
    assert_contrast(
        "focus ring",
        color::FOCUS,
        "button-primary",
        color::BUTTON_PRIMARY,
        2.0,
    );
    // the selection fill stands off every surface (accent 80 vanished on
    // the menu level)
    for (bn, bg) in SURFACES {
        assert!(contrast(color::HIGHLIGHT, bg) > 1.4, "highlight on {bn}");
    }
}

// ── the accent scale ────────────────────────────────────────────────────

fn lin(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn unlin(v: f64) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let c = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

/// OKLab (Ottosson 2020) of an sRGB colour.
fn oklab(c: [u8; 3]) -> [f64; 3] {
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

fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

fn dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (p, q) = (oklab(a), oklab(b));
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
}

#[test]
fn the_accent_scale_is_the_logo_hue_at_carbon_gray_lightness() {
    assert_eq!(rgb(accent::A60), [0x19, 0x7c, 0xb4], "step 60 is the logo");
    let logo = oklab(rgb(accent::A60));
    let logo_h = logo[2].atan2(logo[1]);
    let grays = [
        (10, openflume_app::ui::tokens::carbon::GRAY_10),
        (60, openflume_app::ui::tokens::carbon::GRAY_60),
        (100, openflume_app::ui::tokens::carbon::GRAY_100),
    ];
    let mut last = f64::INFINITY;
    for (step, c) in accent::SCALE {
        let lab = oklab(rgb(c));
        assert!(
            lab[0] < last,
            "lightness falls with the step number ({step})"
        );
        last = lab[0];
        let chroma = lab[1].hypot(lab[2]);
        if chroma > 0.02 {
            let h = lab[2].atan2(lab[1]);
            assert!(
                (h - logo_h).abs() < 0.06,
                "step {step} keeps the logo hue ({:.1}° vs {:.1}°)",
                h.to_degrees(),
                logo_h.to_degrees()
            );
        }
        for (gs, g) in grays {
            if gs == step {
                // generated steps sit on the gray's lightness; the logo (60)
                // is kept exactly and is 0.03 lighter than gray 60
                let tol = if step == 60 { 0.04 } else { 0.01 };
                let gl = oklab(rgb(g))[0];
                assert!(
                    (lab[0] - gl).abs() < tol,
                    "step {step} sits at Carbon gray {gs}'s lightness"
                );
            }
        }
    }
}

// ── colour maps ─────────────────────────────────────────────────────────

/// Machado, Oliveira & Fernandes (2009), severity 1.0.
const CVD: [(&str, [[f64; 3]; 3]); 3] = [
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

fn simulate(c: [u8; 3], m: &[[f64; 3]; 3]) -> [u8; 3] {
    let v = c.map(lin);
    [0, 1, 2].map(|i| unlin(m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2]))
}

fn views() -> Vec<(&'static str, Option<[[f64; 3]; 3]>)> {
    std::iter::once(("normal", None))
        .chain(CVD.iter().map(|(n, m)| (*n, Some(*m))))
        .collect()
}

fn stops(map: ColorMap, view: Option<[[f64; 3]; 3]>) -> Vec<[u8; 3]> {
    map.stops()
        .iter()
        .map(|c| {
            let c = [c.0, c.1, c.2];
            view.map_or(c, |m| simulate(c, &m))
        })
        .collect()
}

#[test]
fn sequential_maps_rise_monotonically_in_lightness_under_every_cvd() {
    for map in [ColorMap::Magnitude, ColorMap::Quality] {
        for (view, m) in views() {
            let l: Vec<f64> = stops(map, m).iter().map(|c| oklab(*c)[0]).collect();
            for (i, w) in l.windows(2).enumerate() {
                assert!(
                    w[1] > w[0],
                    "{map:?} ({view}): OKLab L falls between stops {i} and {}: {:.4} → {:.4}",
                    i + 1,
                    w[0],
                    w[1]
                );
            }
            assert!(
                l[l.len() - 1] - l[0] > 0.5,
                "{map:?} ({view}) spans a wide lightness range"
            );
        }
    }
}

#[test]
fn the_temperature_map_diverges_from_a_light_middle_and_its_ends_differ_under_cvd() {
    for (view, m) in views() {
        let s = stops(ColorMap::Temperature, m);
        let l: Vec<f64> = s.iter().map(|c| oklab(*c)[0]).collect();
        let mid = l.len() / 2;
        assert!(
            l[..=mid].windows(2).all(|w| w[1] > w[0]),
            "({view}) lightness rises from cold to the middle"
        );
        assert!(
            l[mid..].windows(2).all(|w| w[1] < w[0]),
            "({view}) lightness falls from the middle to warm"
        );
        let ends = dist(s[0], s[s.len() - 1]);
        assert!(
            ends > 0.2,
            "({view}) cold and warm stay apart: ΔE_ok {ends:.3}"
        );
    }
    let (cold, warm) = (
        ColorMap::Temperature.sample(0.0),
        ColorMap::Temperature.sample(1.0),
    );
    assert!(
        cold.2 > cold.0 && warm.0 > warm.2,
        "blue is cold, red is warm"
    );
}

#[test]
fn out_of_range_values_keep_the_end_colours() {
    for map in ColorMap::ALL {
        assert_eq!(map.sample(-3.0), map.sample(0.0));
        assert_eq!(map.sample(7.0), map.sample(1.0));
        assert_eq!(map.sample(f64::NAN), map.sample(0.0));
        assert_eq!(colormap::sample(map, 2.0), colormap::sample(map, 1.0));
    }
}

#[test]
fn the_first_eight_series_colours_stay_apart_under_every_cvd() {
    // Carbon orders the palette for adjacent contrast; the plots rarely show
    // more than eight series.  0.05 in OKLab is about 2.5 just-noticeable
    // differences; the tightest pair (protanopia: teal-60 ~ red-50) is 0.053.
    for (view, m) in views() {
        let s: Vec<[u8; 3]> = colormap::CATEGORICAL[..8]
            .iter()
            .map(|(_, c)| {
                let c = rgb(*c);
                m.map_or(c, |m| simulate(c, &m))
            })
            .collect();
        for i in 0..s.len() {
            for j in i + 1..s.len() {
                let d = dist(s[i], s[j]);
                assert!(
                    d >= 0.05,
                    "({view}) series {} and {} are {d:.3} apart",
                    colormap::CATEGORICAL[i].0,
                    colormap::CATEGORICAL[j].0
                );
            }
        }
    }
}

// ── type, spacing, sizes ────────────────────────────────────────────────

#[test]
fn the_type_scale_is_carbon_productive_and_nothing_is_below_12_px() {
    let sizes: std::collections::BTreeSet<u32> = font::ALL.iter().map(|s| s.size as u32).collect();
    assert_eq!(sizes.into_iter().collect::<Vec<_>>(), [12, 13, 16, 20]);
    assert!(font::ALL.iter().all(|s| s.line_height >= s.size));
    let carbon_spacing = [2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 40.0, 48.0];
    assert_eq!(space::ALL.map(|(_, v)| v), carbon_spacing);
    // one line of body text fits a 24 px control with padding to spare
    assert!(font::BODY.row_height() < size::CONTROL_XS - 2.0 * space::S01);
}

#[test]
fn a_stock_button_and_combo_box_are_exactly_control_xs_tall() {
    let ctx = egui::Context::default();
    openflume_app::ui::theme::apply(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    let mut heights = (0.0, 0.0);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                heights.0 = ui.button("Export").rect.height();
                heights.1 = egui::ComboBox::from_id_salt("c")
                    .selected_text("More")
                    .show_ui(ui, |_| {})
                    .response
                    .rect
                    .height();
            });
        });
    });
    assert!(
        (heights.0 - size::CONTROL_XS).abs() < 0.6,
        "button {}",
        heights.0
    );
    assert!(
        (heights.1 - size::CONTROL_XS).abs() < 0.6,
        "combo box {}",
        heights.1
    );
}

// ── fonts ───────────────────────────────────────────────────────────────

#[test]
fn the_bundled_face_leads_after_the_icon_font_with_fallbacks_after_it() {
    // No system font asked for (tests, headless renders): the icon font,
    // then Inter (Hack for code), the Noto symbols, egui's faces.
    let defs = openflume_app::ui::theme::font_definitions();
    for (fam, primary) in [
        (egui::FontFamily::Proportional, "inter-regular"),
        (
            egui::FontFamily::Name(font::FAMILY_SEMIBOLD.into()),
            "inter-semibold",
        ),
        (egui::FontFamily::Monospace, "Hack"),
    ] {
        let chain = &defs.families[&fam];
        let at = |n: &str| chain.iter().position(|c| c == n);
        assert_eq!(
            chain[0],
            if primary == "Hack" {
                "Hack"
            } else {
                openflume_app::ui::icons::FONT_NAME
            },
            "{fam:?}: {chain:?}"
        );
        assert!(at(primary).is_some(), "{fam:?} has {primary}");
        assert!(at("noto-sans-fallback") > at(primary), "{fam:?}: {chain:?}");
        assert!(
            chain.iter().any(|n| n == "Hack"),
            "the symbol fallback stays"
        );
        for n in chain {
            assert!(defs.font_data.contains_key(n), "{n} is loaded");
        }
    }
    // The bundled line box is what the control heights were sized with.
    let face =
        owned_ttf_parser::Face::parse(openflume_app::ui::fonts::BUNDLED_REGULAR.1, 0).unwrap();
    let em = f32::from(face.ascender() - face.descender() + face.line_gap())
        / f32::from(face.units_per_em());
    assert!((em - size::FONT_ROW_EM).abs() < 1e-6, "{em}");
}

#[test]
fn the_ui_symbols_have_glyphs_in_every_style() {
    let ctx = egui::Context::default();
    openflume_app::ui::theme::apply(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    let needed = "→←↑↓↔⇔▲▼●○▾▸°²³·×±≤≥≈−–—…ṁΔρμηλσθφωπ₀₁₂₃⁻¹ˣ′″0Oo1lI";
    for style in font::ALL {
        let id = style.font_id();
        let missing: String =
            ctx.fonts_mut(|f| needed.chars().filter(|c| !f.has_glyph(&id, *c)).collect());
        assert!(
            missing.is_empty(),
            "{}: no glyph for {missing:?}",
            style.name
        );
    }
}

/// The bundled Inter's digits map to its tabular figures (`tnum` baked in
/// by `assets/fonts/fetch-fonts.py`; the system faces get the same at load,
/// `tests/system_fonts.rs`), so numbers in columns line up in every style
/// without OpenType shaping, which egui does not do.
#[test]
fn the_digits_are_tabular_in_every_style() {
    let ctx = egui::Context::default();
    openflume_app::ui::theme::apply(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    for style in font::ALL {
        let id = style.font_id();
        let widths: Vec<f32> =
            ctx.fonts_mut(|f| ('0'..='9').map(|c| f.glyph_width(&id, c)).collect());
        let (lo, hi) = widths
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), w| (lo.min(*w), hi.max(*w)));
        assert!(
            hi - lo < 0.01,
            "{}: digit advances {widths:?} are not tabular",
            style.name
        );
    }
}

// ── the specimen ────────────────────────────────────────────────────────

#[test]
fn every_specimen_page_renders_without_id_clashes() {
    for page in Page::ALL {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1440.0, 900.0))
            .build_state(
                |ctx, app: &mut SpecimenApp| {
                    ctx.options_mut(|o| o.warn_on_id_clash = true);
                    let mut frame = eframe::Frame::_new_kittest();
                    eframe::App::update(app, ctx, &mut frame);
                },
                SpecimenApp::new(page),
            );
        h.run_steps(4);
        let clashes: Vec<String> = h
            .output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.contains('🔥') => {
                    Some(t.galley.job.text.clone())
                }
                _ => None,
            })
            .collect();
        assert!(clashes.is_empty(), "{page:?}: {clashes:?}");
    }
}

/// On the black plot area the grid recedes (minor < major < 2:1), the axis
/// labels are readable (`secondaryLabel`, ≥ 4.5:1) and the time cursor
/// stands out more than any grid line.
#[test]
fn the_plot_grid_recedes_behind_labels_cursor_and_series() {
    let bg = color::BACKGROUND;
    let (minor, major) = (
        contrast(color::PLOT_GRID_MINOR, bg),
        contrast(color::PLOT_GRID_MAJOR, bg),
    );
    assert!(minor < major && major < 2.0, "grid {minor:.2} / {major:.2}");
    assert_contrast(
        "plot axis label",
        color::PLOT_AXIS_LABEL,
        "background",
        bg,
        4.5,
    );
    assert!(contrast(color::PLOT_CURSOR, bg) > 3.0 * major);
    for i in 0..8 {
        assert!(contrast(colormap::series(i), bg) > major, "series {i}");
    }
}

/// The roles whose step depends on the level (`Level::error_text`,
/// `Level::field`) hold 4.5:1 on every level: a destructive menu item
/// (3.9:1 with the docked step) and a unit inside a field in a dialog
/// (4.4:1 with the docked fill) included.
#[test]
fn per_level_steps_keep_error_text_and_units_in_fields_at_4_5_to_1() {
    for level in Level::ALL {
        let bg = level.fill();
        assert_contrast("error text", level.error_text(), level.name(), bg, 4.5);
        let (rest, hover) = level.field();
        assert_contrast(
            "unit in a field",
            color::TEXT_SECONDARY,
            level.name(),
            over(rest, bg),
            4.5,
        );
        assert_contrast(
            "value in a field",
            color::TEXT_PRIMARY,
            level.name(),
            over(hover, bg),
            4.5,
        );
    }
    // The two cases that failed before, by name.
    assert_contrast(
        "Delete in a menu",
        Level::Popover.error_text(),
        "popover",
        Level::Popover.fill(),
        4.5,
    );
    assert_contrast(
        "unit in a dialog field",
        color::TEXT_SECONDARY,
        "modal",
        over(Level::Modal.field().0, Level::Modal.fill()),
        4.5,
    );
}
