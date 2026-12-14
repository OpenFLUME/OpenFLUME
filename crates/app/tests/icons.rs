//! The icon font: every named icon has a glyph in the embedded subset, and the
//! subset stays small (the web build ships it in the wasm).

use egui::FontId;
use openflume_app::ui::icons::{FONT_BYTES, Icon};

#[test]
fn every_icon_has_a_glyph_in_the_embedded_font() {
    let ctx = egui::Context::default();
    openflume_app::ui::theme::apply(&ctx);
    // Fonts are applied at the start of the next frame.
    let _ = ctx.run(egui::RawInput::default(), |_| {});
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
