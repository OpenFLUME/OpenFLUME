//! The icon font: every named icon has a glyph in the embedded subset, and the
//! subset stays small (the web build ships it in the wasm).

// Probes the font chain directly, below the type tokens.
#![allow(clippy::disallowed_methods)]

use egui::FontId;
use openflume_app::ui::icons::{FONT_BYTES, Icon};

#[test]
fn every_icon_has_a_glyph_in_the_embedded_font() {
    let ctx = egui::Context::default();
    openflume_app::ui::theme::apply(&ctx);
    // Fonts are applied at the start of the next frame.
    ctx.run_ui(egui::RawInput::default(), |_| {})
        .textures_delta
        .clear();
    // Control: the check can fail (an unassigned private-use codepoint).
    assert!(!ctx.fonts_mut(|f| f.has_glyph(&FontId::proportional(14.0), '\u{F8FE}')));
    let missing: Vec<String> = ctx.fonts_mut(|f| {
        Icon::ALL
            .iter()
            .filter(|i| !f.has_glyphs(&FontId::proportional(14.0), i.glyph()))
            .map(|i| format!("{i:?}"))
            .collect()
    });
    assert!(
        missing.is_empty(),
        "icons missing from assets/fonts/phosphor-subset.ttf (run subset-icons.py): {missing:?}"
    );
}

#[test]
fn icon_glyphs_are_single_private_use_characters() {
    for i in Icon::ALL {
        let mut chars = i.glyph().chars();
        let c = chars.next().expect("a glyph");
        assert!(chars.next().is_none(), "{i:?} is one character");
        assert!(
            ('\u{E000}'..='\u{F8FF}').contains(&c),
            "{i:?} is in the private-use area, so it can never shadow text"
        );
    }
}

#[test]
fn the_subset_font_stays_small() {
    // The full Phosphor Regular font is 488 KB; the subset carries ~80 glyphs.
    assert!(
        FONT_BYTES.len() < 40 * 1024,
        "subset font is {} bytes",
        FONT_BYTES.len()
    );
}

#[test]
fn the_window_icon_decodes_to_the_256_px_mark() {
    let icon = openflume_app::platform::window_icon().expect("assets/icon-256.png decodes");
    assert_eq!((icon.width, icon.height), (256, 256));
    assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    // The mark's blue (#197cb4) is there, on a transparent ground.
    let px = |x: usize, y: usize| &icon.rgba[(y * 256 + x) * 4..(y * 256 + x) * 4 + 4];
    assert_eq!(px(0, 0)[3], 0, "the corner is transparent");
    assert!(
        icon.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 255 && (p[0], p[1], p[2]) == (0x19, 0x7c, 0xb4)),
        "the mark is drawn in the OpenFLUME blue"
    );
}

#[test]
fn the_web_favicon_is_the_same_mark_as_the_site() {
    let app = include_str!("../assets/favicon.svg");
    let site = include_str!("../../../docs/public/favicon.svg");
    assert_eq!(
        app, site,
        "crates/app/assets/favicon.svg drifted from docs/public/favicon.svg"
    );
}

#[test]
fn the_web_social_image_is_the_same_as_the_site() {
    let app = include_bytes!("../assets/og-image.png");
    let site = include_bytes!("../../../docs/public/og-image.png");
    assert!(
        app == site,
        "crates/app/assets/og-image.png drifted from docs/public/og-image.png (run tools/render-og-image.py)"
    );
}
