//! Colours and egui style: the dark studio theme of `index.css` and the diagram
//! palette of `canvasPalette.ts`.
//!
//! Two rules keep the drawing readable: a base colour says which NETWORK an
//! element belongs to (cyan fluid, copper thermal), never a magnitude (that is
//! the colour-by ramp's job); and amber belongs to SELECTION alone.

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};

pub const BG_0: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const BG_1: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);
pub const BG_2: Color32 = Color32::from_rgb(0x29, 0x29, 0x29);
pub const BG_3: Color32 = Color32::from_rgb(0x35, 0x35, 0x35);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x18, 0x18, 0x18);
pub const LINE_1: Color32 = Color32::from_rgb(0x39, 0x39, 0x39);
pub const LINE_2: Color32 = Color32::from_rgb(0x51, 0x51, 0x51);
pub const LINE_FOCUS: Color32 = Color32::from_rgb(0x4b, 0x9b, 0xc9);
pub const TEXT_1: Color32 = Color32::from_rgb(0xe6, 0xe6, 0xe6);
pub const TEXT_2: Color32 = Color32::from_rgb(0xb5, 0xb5, 0xb5);
pub const TEXT_3: Color32 = Color32::from_rgb(0x85, 0x85, 0x85);
pub const ACCENT: Color32 = Color32::from_rgb(0x19, 0x7c, 0xb4);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x39, 0x8e, 0xbe);
/// Selection / pending-connect ONLY.
pub const SELECT: Color32 = Color32::from_rgb(0xc9, 0x9a, 0x43);
pub const OK: Color32 = Color32::from_rgb(0x58, 0xb9, 0x8b);
pub const WARN: Color32 = Color32::from_rgb(0xc9, 0x9a, 0x43);
pub const DANGER: Color32 = Color32::from_rgb(0xd6, 0x6b, 0x7c);
pub const INFO: Color32 = Color32::from_rgb(0x59, 0xa9, 0xba);

// Diagram palette (canvasPalette.ts).
pub const NODE_FLUID: Color32 = Color32::from_rgb(0x2f, 0x91, 0xc6);
pub const NODE_BOUNDARY: Color32 = Color32::from_rgb(0x2f, 0xa3, 0x96);
pub const EDGE_BRANCH: Color32 = Color32::from_rgb(0x7e, 0x9e, 0xae);
pub const NODE_SOLID: Color32 = Color32::from_rgb(0xcd, 0x85, 0x70);
pub const NODE_AMBIENT: Color32 = Color32::from_rgb(0xa1, 0x63, 0x53);
pub const EDGE_CONDUCTOR: Color32 = Color32::from_rgb(0xd0, 0x90, 0x80);
pub const EDGE_RADIATION: Color32 = Color32::from_rgb(0xd0, 0x8a, 0x68);
pub const NODE_OUTLINE: Color32 = Color32::from_rgb(0x13, 0x13, 0x13);
pub const NODE_GHOST: Color32 = Color32::from_rgb(0x7a, 0x7a, 0x7a);
pub const GROUP_FILL: Color32 = Color32::from_rgb(0x1c, 0x2a, 0x32);
pub const GROUP_LINE: Color32 = Color32::from_rgb(0x3d, 0x62, 0x73);
pub const GRID_MINOR: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2b);
pub const GRID_MAJOR: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
pub const NOTE_PAPER: Color32 = Color32::from_rgb(0x26, 0x23, 0x20);
pub const NOTE_LINE: Color32 = Color32::from_rgb(0x3f, 0x38, 0x2e);
pub const NOTE_EDGE: Color32 = Color32::from_rgb(0x8a, 0x75, 0x50);

/// A stroke with an explicit `f32` width (avoids the float-literal fallback lint
/// on `Stroke::new`'s `impl Into<f32>` parameter).
pub fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Install the studio dark style and font fallbacks.
///
/// egui's bundled proportional fonts lack the arrows and geometric shapes the UI
/// uses (`→ ▲ ● ▾`); the monospace "Hack" font that ships with egui has them, so
/// it is appended as a fallback.
pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.push("Hack".to_owned());
    }
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    let mut v = Visuals::dark();
    v.panel_fill = BG_1;
    v.window_fill = BG_3;
    v.extreme_bg_color = BG_INPUT;
    v.faint_bg_color = BG_2;
    v.window_stroke = Stroke::new(1.0_f32, LINE_2);
    v.override_text_color = Some(TEXT_1);
    v.hyperlink_color = ACCENT_HOVER;
    v.selection.bg_fill = with_alpha(ACCENT, 90);
    v.selection.stroke = Stroke::new(1.0_f32, LINE_FOCUS);
    let r = CornerRadius::same(4);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_fill = BG_1;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE_1);
    v.widgets.inactive.bg_fill = BG_2;
    v.widgets.inactive.weak_bg_fill = BG_2;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE_1);
    v.widgets.hovered.bg_fill = BG_3;
    v.widgets.hovered.weak_bg_fill = BG_3;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, LINE_2);
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.active.weak_bg_fill = ACCENT;
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(10.5, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(12.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Heading,
            FontId::new(16.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        ),
    ]
    .into();
    ctx.set_style(style);
}
