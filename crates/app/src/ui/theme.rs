//! Colours and egui style: the dark studio theme of `index.css` and the diagram
//! palette of `canvasPalette.ts`.
//!
//! Two rules keep the drawing readable: a base colour says which NETWORK an
//! element belongs to (cyan fluid, copper thermal), never a magnitude (that is
//! the colour-by ramp's job); and amber belongs to SELECTION alone.

use egui::{Color32, CornerRadius, FontFamily, FontId, RichText, Stroke, TextStyle, Ui, Visuals};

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
/// The 3D ground grid's major lines: a step brighter, since the grid is
/// faded with distance and viewing angle.
pub const GRID_MAJOR_3D: Color32 = Color32::from_rgb(0x4c, 0x4c, 0x4c);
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

// ── Spacing ─────────────────────────────────────────────────────────────
//
// One scale for every panel, so the docks, the workspace tabs and the dialogs
// breathe the same.  Values are logical points.

/// Gap between related widgets in a row or column.
pub const SPACE_SM: f32 = 4.0;
/// Gap between groups inside a card.
pub const SPACE_MD: f32 = 8.0;
/// Gap between cards / sections.
pub const SPACE_LG: f32 = 12.0;
/// Inner margin of a side dock (outline, inspector).
pub const DOCK_MARGIN: i8 = 10;
/// Inner margin of a workspace tab's page (Setup, Sweep, Results): the content
/// never touches the panel edge.
pub const PAGE_MARGIN_X: i8 = 20;
pub const PAGE_MARGIN_Y: i8 = 14;
/// Inner margin of a card.
pub const CARD_MARGIN: i8 = 12;
/// Corner radius of cards and banners.
pub const CARD_RADIUS: u8 = 6;
/// Setup forms stay readable on wide windows; plots and tables use the width.
pub const FORM_MAX_WIDTH: f32 = 720.0;

// ── Form placeholders ───────────────────────────────────────────────────
//
// `ui::form` takes ALL of its styling from the items below, so adopting the
// design system means repointing them, not editing the components.  They
// are PLACEHOLDERS: each currently points at an existing token or reproduces
// the styling the Setup pages already use (`inspector::widgets::section`,
// `labelled`, `hint`); none is a design decision.  The layout widths are
// the existing control widths of `inspector::widgets`.

/// Section title of a form.
pub fn form_section_title(text: &str) -> RichText {
    RichText::new(text.to_uppercase()).size(10.0).color(TEXT_3)
}
/// Field label.
pub fn form_label(text: &str) -> RichText {
    RichText::new(text).small().color(TEXT_2)
}
/// Field label of a control that has no effect in the current configuration.
pub fn form_label_inactive(text: &str) -> RichText {
    RichText::new(text).small().color(TEXT_3)
}
/// Help, notes and descriptions.
pub fn form_help(text: &str) -> RichText {
    RichText::new(text).small().color(TEXT_3)
}
/// Inline error under a control.
pub fn form_error(text: &str) -> RichText {
    RichText::new(text).small().color(DANGER)
}
/// Column headers, units and metadata.
pub fn form_caption(text: &str) -> RichText {
    RichText::new(text).small().color(TEXT_3)
}
/// Headline of a summary callout.
pub fn form_callout_title(text: &str) -> RichText {
    RichText::new(text).strong()
}
/// Accent (left edge) and tint of a summary callout.
pub const FORM_CALLOUT_ACCENT: Color32 = INFO;
pub const FORM_CALLOUT_TINT_ALPHA: u8 = 24;
/// Accent of a suggestion callout (an action the user can take).
pub const FORM_SUGGEST_ACCENT: Color32 = ACCENT_HOVER;
/// Corner radius of a callout.
pub const FORM_CALLOUT_RADIUS: u8 = CARD_RADIUS;
/// Inner margin of a callout.
pub const FORM_CALLOUT_MARGIN: i8 = CARD_MARGIN;
/// Gap between a control and its own help.
pub const FORM_GAP_HELP: f32 = 2.0;
/// Gap between two field rows.
pub const FORM_GAP_ROW: f32 = SPACE_SM;
/// Gap above a section (and an advanced group).
pub const FORM_GAP_SECTION: f32 = SPACE_LG;
/// Gap between a section header and its first row.
pub const FORM_GAP_HEADER: f32 = SPACE_SM;
/// Width of the label column of a wide form.
pub const FORM_LABEL_WIDTH: f32 = 190.0;
/// Width of selects and text controls (`widgets::select`).
pub const FORM_CONTROL_WIDTH: f32 = 190.0;
/// Width of a number field (`widgets::plain_number`).
pub const FORM_NUMBER_WIDTH: f32 = 120.0;
/// Help lines wrap at this width (the line-length cap).
pub const FORM_HELP_MAX_WIDTH: f32 = 440.0;
/// Below this content width a form stacks each label above its control.
pub const FORM_STACK_BELOW: f32 = 560.0;

/// The frame of the toolbar and the tab strip: a little air above and below.
pub fn bar_frame(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(10, 6))
}

/// The frame of a modal dialog: popup chrome with a roomy margin.
pub fn dialog_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(16))
}

/// The frame of a side dock: the same margin on all four sides.
pub fn dock_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_1)
        .inner_margin(egui::Margin::same(DOCK_MARGIN))
}

/// The frame of a workspace tab's page.
pub fn page_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_0)
        .inner_margin(egui::Margin::symmetric(PAGE_MARGIN_X, PAGE_MARGIN_Y))
}

/// A card: a bordered panel grouping one topic of a page.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_1)
        .stroke(Stroke::new(1.0_f32, LINE_1))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::same(CARD_MARGIN))
}

/// The shared page of the Setup, Sweep and Results tabs: a vertical scroll
/// area (its bar at the panel edge) holding [`page_frame`] margins around the
/// content, which is as wide as the panel allows.
///
/// `max_width` caps forms (see [`FORM_MAX_WIDTH`]); `None` uses the full width.
pub fn tab_page<R>(
    ui: &mut Ui,
    id: &str,
    max_width: Option<f32>,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    egui::ScrollArea::vertical()
        .id_salt(("tab-page", id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            page_frame()
                .show(ui, |ui| {
                    let w = ui.available_width();
                    ui.set_width(max_width.map_or(w, |m| w.min(m)));
                    content(ui)
                })
                .inner
        })
        .inner
}

/// A section header: a small-caps title with a hairline under it.
pub fn section_header(ui: &mut Ui, title: &str) {
    ui.add_space(SPACE_SM);
    ui.label(
        RichText::new(title.to_uppercase())
            .small()
            .strong()
            .color(TEXT_3),
    );
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE_1);
    ui.add_space(SPACE_SM);
}

/// Fallback faces, in order, for characters the primary face, the icon font
/// and egui's bundled faces lack (`ṁ`, `ˣ`, …).  They come last in both the
/// proportional and the monospace chain, so they never replace a glyph the
/// primary face has; switching the primary face (or adding a script) is a
/// matter of this list.  `tests/glyph_coverage.rs` fails when any character
/// the UI shows has no glyph in the chain.
///
/// `noto-sans-fallback`: Noto Sans Light (SIL OFL 1.1,
/// `assets/fonts/LICENSE-noto-sans.txt`), subset to whole Unicode blocks by
/// `assets/fonts/subset-fallback.py` (~60 KiB).
pub const FALLBACK_FONTS: &[(&str, &[u8])] = &[(
    "noto-sans-fallback",
    include_bytes!("../../assets/fonts/noto-sans-fallback.ttf"),
)];

/// Install the studio dark style and font fallbacks.
///
/// egui's bundled proportional fonts lack the arrows and geometric shapes the UI
/// uses (`→ ▲ ● ▾`); the monospace "Hack" font that ships with egui has them, so
/// it is appended as a fallback.  The icon font (see [`super::icons`]) is
/// registered right after the primary face in the proportional family, so an
/// icon codepoint resolves to it before any fallback.
pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        super::icons::FONT_NAME.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(super::icons::FONT_BYTES)),
    );
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.insert(1, super::icons::FONT_NAME.to_owned());
        family.push("Hack".to_owned());
    }
    for (name, bytes) in FALLBACK_FONTS {
        fonts.font_data.insert(
            (*name).to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(chain) = fonts.families.get_mut(&family) {
                chain.push((*name).to_owned());
            }
        }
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
