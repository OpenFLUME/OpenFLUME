//! The egui style built from [`super::tokens`], the shared frames, and the
//! legacy colour names the screens still use.
//!
//! [`apply`] installs the fonts and maps every token onto egui's `Style`
//! (widget states, selection, window and panel fills, separators, scroll
//! bars, tooltips, menus, combo boxes, text styles, spacing), so stock
//! widgets come out right with no per-call styling.  The rules are in
//! `docs/dev/design-system.md`.
//!
//! Two rules keep the drawing readable: a base colour says which NETWORK an
//! element belongs to (teal fluid, copper thermal), never a magnitude (that is
//! the colour map's job); and the accent belongs to SELECTION and interaction.

use egui::{FontFamily, FontId, RichText, Stroke, TextStyle, Ui, Visuals};

pub use super::tokens::color::with_alpha;
use super::tokens::{color, elevation, font, radius, size, space, stroke as stroke_w};

// ── Legacy names ────────────────────────────────────────────────────────
//
// The screens predate the tokens and name these.  Each is now an alias of a
// role, so the whole app takes the design system's colours without a
// migration; new code names the role (`tokens::color::…`) instead, and the
// migration replaces these one screen at a time.

use egui::Color32;

pub const BG_0: Color32 = color::BACKGROUND;
pub const BG_1: Color32 = color::LAYER_01;
pub const BG_2: Color32 = color::LAYER_02;
pub const BG_3: Color32 = color::LAYER_03;
pub const BG_INPUT: Color32 = color::FIELD;
pub const LINE_1: Color32 = color::BORDER_SUBTLE_00;
pub const LINE_2: Color32 = color::BORDER_SUBTLE_01;
pub const LINE_FOCUS: Color32 = color::FOCUS;
pub const TEXT_1: Color32 = color::TEXT_PRIMARY;
pub const TEXT_2: Color32 = color::TEXT_SECONDARY;
pub const TEXT_3: Color32 = color::TEXT_HELPER;
pub const ACCENT: Color32 = color::BUTTON_PRIMARY;
pub const ACCENT_HOVER: Color32 = color::LINK_PRIMARY;
/// Selection / pending-connect ONLY.
pub const SELECT: Color32 = color::SELECTION;
pub const OK: Color32 = color::SUPPORT_SUCCESS;
pub const WARN: Color32 = color::SUPPORT_WARNING;
/// Used as text and icon colour, so the legible error text role.
pub const DANGER: Color32 = color::TEXT_ERROR;
/// Used as text, so the link step of the accent.
pub const INFO: Color32 = color::LINK_PRIMARY;

pub const NODE_FLUID: Color32 = color::DIAGRAM_FLUID;
pub const NODE_BOUNDARY: Color32 = color::DIAGRAM_BOUNDARY;
pub const EDGE_BRANCH: Color32 = color::DIAGRAM_BRANCH;
pub const NODE_SOLID: Color32 = color::DIAGRAM_SOLID;
pub const NODE_AMBIENT: Color32 = color::DIAGRAM_AMBIENT;
pub const EDGE_CONDUCTOR: Color32 = color::DIAGRAM_CONDUCTOR;
pub const EDGE_RADIATION: Color32 = color::DIAGRAM_RADIATION;
pub const NODE_OUTLINE: Color32 = color::DIAGRAM_OUTLINE;
pub const NODE_GHOST: Color32 = color::DIAGRAM_GHOST;
pub const GROUP_FILL: Color32 = color::DIAGRAM_GROUP_FILL;
pub const GROUP_LINE: Color32 = color::DIAGRAM_GROUP_LINE;
pub const GRID_MINOR: Color32 = color::DIAGRAM_GRID_MINOR;
pub const GRID_MAJOR: Color32 = color::DIAGRAM_GRID_MAJOR;
/// The 3D ground grid's major lines: a step brighter, since the grid is
/// faded with distance and viewing angle.
pub const GRID_MAJOR_3D: Color32 = color::DIAGRAM_GRID_MAJOR_3D;
pub const NOTE_PAPER: Color32 = color::NOTE_PAPER;
pub const NOTE_LINE: Color32 = color::NOTE_LINE;
pub const NOTE_EDGE: Color32 = color::NOTE_EDGE;

/// A stroke with an explicit `f32` width (avoids the float-literal fallback lint
/// on `Stroke::new`'s `impl Into<f32>` parameter).
pub fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

// ── Spacing (legacy names, now on the Carbon scale) ─────────────────────

/// Gap between related widgets in a row or column.
pub const SPACE_SM: f32 = space::S02;
/// Gap between groups inside a card.
pub const SPACE_MD: f32 = space::S03;
/// Gap between cards / sections.
pub const SPACE_LG: f32 = space::S04;
/// Inner margin of a side dock (outline, inspector): a tool window's padding.
pub const DOCK_MARGIN: i8 = space::m(space::S03);
/// Inner margin of a workspace tab's page (Setup, Sweep, Results): the content
/// never touches the panel edge.
pub const PAGE_MARGIN_X: i8 = space::m(space::S06);
pub const PAGE_MARGIN_Y: i8 = space::m(space::S05);
/// Inner margin of a card.
pub const CARD_MARGIN: i8 = space::m(space::S04);
/// Corner radius of cards and banners.
pub const CARD_RADIUS: u8 = radius::SURFACE.nw;
/// Setup forms stay readable on wide windows; plots and tables use the width.
pub const FORM_MAX_WIDTH: f32 = size::FORM_MAX_WIDTH;

// ── Form styling (`ui::form`) ────────────────────────────────────────────
//
// `ui::form` takes ALL of its styling from the items below; they were
// placeholders on `ux/setup-forms` and now point at the design tokens.

/// Section title of a form (`HEADING_01`, sentence case as Carbon writes it).
pub fn form_section_title(text: &str) -> RichText {
    font::HEADING_01.rich(text).color(color::TEXT_PRIMARY)
}
/// Field label (`LABEL`).
pub fn form_label(text: &str) -> RichText {
    font::LABEL.rich(text).color(color::TEXT_SECONDARY)
}
/// Field label of a control that has no effect in the current configuration
/// (Carbon's disabled label; the reason is helper text beside it).
pub fn form_label_inactive(text: &str) -> RichText {
    font::LABEL.rich(text).color(color::TEXT_DISABLED)
}
/// Help, notes and descriptions (`HELPER`).
pub fn form_help(text: &str) -> RichText {
    font::HELPER.rich(text).color(color::TEXT_HELPER)
}
/// Inline error under a control.
pub fn form_error(text: &str) -> RichText {
    font::HELPER.rich(text).color(color::TEXT_ERROR)
}
/// Column headers, units and metadata.
pub fn form_caption(text: &str) -> RichText {
    font::LABEL.rich(text).color(color::TEXT_HELPER)
}
/// Headline of a summary callout.
pub fn form_callout_title(text: &str) -> RichText {
    font::HEADING_01.rich(text).color(color::TEXT_PRIMARY)
}
/// Accent (left edge) of a summary callout: an info notification.
pub const FORM_CALLOUT_ACCENT: Color32 = color::SUPPORT_INFO;
/// The callout's tint over its layer: low enough that the fill reads as a
/// raised surface (`layer-02`-like), not as a coloured block.
pub const FORM_CALLOUT_TINT_ALPHA: u8 = 24;
/// Accent of a suggestion callout (an action the user can take).
pub const FORM_SUGGEST_ACCENT: Color32 = color::SUPPORT_SUCCESS;
/// Corner radius of a callout (a surface).
pub const FORM_CALLOUT_RADIUS: u8 = radius::SURFACE.nw;
/// Inner margin of a callout.
pub const FORM_CALLOUT_MARGIN: i8 = space::m(space::S04);
/// Gap between a control and its own help.
pub const FORM_GAP_HELP: f32 = space::S01;
/// Gap between two field rows.
pub const FORM_GAP_ROW: f32 = space::S03;
/// Gap above a section (and an advanced group).
pub const FORM_GAP_SECTION: f32 = space::S06;
/// Gap between a section header and its first row.
pub const FORM_GAP_HEADER: f32 = space::S03;
/// Width of the label column of a wide form (the property-sheet column).
pub const FORM_LABEL_WIDTH: f32 = size::FORM_LABEL_WIDTH;
/// Width of selects and text controls.
pub const FORM_CONTROL_WIDTH: f32 = size::FORM_CONTROL_WIDTH;
/// Width of a number field.
pub const FORM_NUMBER_WIDTH: f32 = size::FORM_NUMBER_WIDTH;
/// Help lines wrap at this width (the line-length cap).
pub const FORM_HELP_MAX_WIDTH: f32 = size::FORM_HELP_MAX_WIDTH;
/// Below this content width a form stacks each label above its control.
pub const FORM_STACK_BELOW: f32 = size::FORM_STACK_BELOW;

/// The frame of a bar (the toolbar, the status bar): the tool-window
/// padding at the sides, none above or below, so the bar's one row
/// (`components::row` at `CONTROL_SM` or `CONTROL_XS`) is its height.
pub fn bar_frame(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(space::m(space::S03), 0))
}

/// The frame of a notice strip under the toolbar (load errors, the
/// autosave recovery): the dock's layer with the tool-window padding, holding
/// `components::inline_notification`s.
pub fn notice_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(color::LAYER_01)
        .inner_margin(egui::Margin::same(space::m(space::S03)))
}

/// The frame of a modal dialog: popup chrome with a roomy margin.
pub fn dialog_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(space::m(space::S05)))
}

/// The frame of a tool window (the side docks, the results dock): the
/// tool-window padding at the sides and the bottom, none on top, where its
/// `CONTROL_SM` header row starts (level with the editor tabs).
pub fn dock_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(color::LAYER_01)
        .inner_margin(egui::Margin {
            left: DOCK_MARGIN,
            right: DOCK_MARGIN,
            top: 0,
            bottom: DOCK_MARGIN,
        })
}

/// The frame of a workspace tab's page.
pub fn page_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(color::BACKGROUND)
        .inner_margin(egui::Margin::symmetric(PAGE_MARGIN_X, PAGE_MARGIN_Y))
}

/// A card: a bordered panel grouping one topic of a page.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(color::LAYER_01)
        .stroke(stroke_w::border(color::BORDER_SUBTLE_00))
        .corner_radius(radius::SURFACE)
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

/// A section header: a `HEADING_01` title with a hairline under it (see
/// `components::section_header` for the version with actions).
pub fn section_header(ui: &mut Ui, title: &str) {
    super::components::section_header(ui, title);
}

/// Fallback faces, in order, for characters the primary face (IBM Plex) and
/// the icon font lack (`ˣ`, `⋯` and other math operators; Greek in the Mono
/// face).  Every chain is the primary face, the icon font,
/// these, then egui's bundled faces (Hack, Ubuntu, emoji), so a fallback never
/// replaces a glyph the primary face has; switching the primary face (or
/// adding a script) is a matter of this list.  `tests/glyph_coverage.rs`
/// fails when any character the UI shows has no glyph in the chain.
///
/// `noto-sans-fallback`: Noto Sans Regular (SIL OFL 1.1,
/// `assets/fonts/LICENSE-noto-sans.txt`), subset to whole Unicode blocks by
/// `assets/fonts/subset-fallback.py`, at the primary face's regular weight.
pub const FALLBACK_FONTS: &[(&str, &[u8])] = &[(
    "noto-sans-fallback",
    include_bytes!("../../assets/fonts/noto-sans-fallback.ttf"),
)];

/// egui's bundled faces, last: Hack for the geometric shapes (▲ ● ▾) Noto
/// Sans lacks, then Ubuntu and the emoji faces.
const EGUI_FALLBACKS: [&str; 4] = [
    "Hack",
    "Ubuntu-Light",
    "NotoEmoji-Regular",
    "emoji-icon-font",
];

const PLEX_SANS_REGULAR: &str = "plex-sans-regular";
const PLEX_SANS_SEMIBOLD: &str = "plex-sans-semibold";
const PLEX_MONO_REGULAR: &str = "plex-mono-regular";

/// The primary faces: IBM Plex Sans and Mono, the unmodified release files
/// (SIL OFL 1.1, Reserved Font Name "Plex", `assets/fonts/LICENSE-plex.txt`;
/// fetched and pinned by `assets/fonts/fetch-fonts.py`).
pub const FONT_FILES: [(&str, &[u8]); 3] = [
    (
        PLEX_SANS_REGULAR,
        include_bytes!("../../assets/fonts/IBMPlexSans-Regular.ttf"),
    ),
    (
        PLEX_SANS_SEMIBOLD,
        include_bytes!("../../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    ),
    (
        PLEX_MONO_REGULAR,
        include_bytes!("../../assets/fonts/IBMPlexMono-Regular.ttf"),
    ),
];

/// The font definitions: IBM Plex Sans (regular and semibold families) and
/// Plex Mono, each followed by the icon font, [`FALLBACK_FONTS`] and egui's
/// faces.
pub fn font_definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        super::icons::FONT_NAME.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(super::icons::FONT_BYTES)),
    );
    for (name, bytes) in FONT_FILES.iter().chain(FALLBACK_FONTS) {
        fonts.font_data.insert(
            (*name).to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
    }
    let chain = |primary: &str| {
        [primary, super::icons::FONT_NAME]
            .into_iter()
            .chain(FALLBACK_FONTS.iter().map(|(n, _)| *n))
            .chain(EGUI_FALLBACKS)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    fonts
        .families
        .insert(FontFamily::Proportional, chain(PLEX_SANS_REGULAR));
    fonts.families.insert(
        FontFamily::Name(font::FAMILY_SEMIBOLD.into()),
        chain(PLEX_SANS_SEMIBOLD),
    );
    fonts
        .families
        .insert(FontFamily::Monospace, chain(PLEX_MONO_REGULAR));
    fonts
}

fn font_id(style: &font::TypeStyle) -> FontId {
    style.font_id()
}

/// The style: every token mapped onto egui.
pub fn style(base: &egui::Style) -> egui::Style {
    let mut style = base.clone();
    let mut v = Visuals::dark();
    let border = stroke_w::border;

    v.panel_fill = color::LAYER_01;
    v.window_fill = color::LAYER_02;
    v.window_stroke = border(color::BORDER_SUBTLE_01);
    v.window_corner_radius = radius::SURFACE;
    v.menu_corner_radius = radius::SURFACE;
    v.window_shadow = elevation::FLOATING;
    v.popup_shadow = elevation::FLOATING;
    v.extreme_bg_color = color::BACKGROUND;
    v.text_edit_bg_color = Some(color::FIELD);
    v.faint_bg_color = color::LAYER_HOVER_01;
    v.code_bg_color = color::LAYER_02;
    v.override_text_color = None;
    v.weak_text_color = Some(color::TEXT_HELPER);
    v.hyperlink_color = color::LINK_PRIMARY;
    v.warn_fg_color = color::SUPPORT_WARNING;
    v.error_fg_color = color::TEXT_ERROR;
    v.selection.bg_fill = color::HIGHLIGHT;
    v.selection.stroke = stroke_w::focus(color::FOCUS);
    v.text_cursor.stroke = stroke_w::focus(color::TEXT_PRIMARY);
    v.slider_trailing_fill = true;
    v.striped = false;
    v.indent_has_left_vline = true;

    // Labels, separators, frames of non-interactive groups.
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = color::LAYER_01;
    w.noninteractive.weak_bg_fill = color::LAYER_01;
    w.noninteractive.bg_stroke = border(color::BORDER_SUBTLE_01);
    w.noninteractive.fg_stroke = border(color::TEXT_PRIMARY);
    // At rest: a raised secondary control; fields are inset (`FIELD`), both
    // edged with the strong border (≥ 3:1 on LAYER_01, WCAG 1.4.11).
    w.inactive.bg_fill = color::FIELD;
    w.inactive.weak_bg_fill = color::BUTTON_SECONDARY;
    w.inactive.bg_stroke = border(color::BORDER_STRONG_01);
    w.inactive.fg_stroke = border(color::TEXT_PRIMARY);
    w.hovered.bg_fill = color::FIELD_HOVER;
    w.hovered.weak_bg_fill = color::BUTTON_SECONDARY_HOVER;
    w.hovered.bg_stroke = border(color::BORDER_STRONG_02);
    w.hovered.fg_stroke = border(color::TEXT_PRIMARY);
    w.active.bg_fill = color::INTERACTIVE;
    w.active.weak_bg_fill = color::BUTTON_SECONDARY_ACTIVE;
    w.active.bg_stroke = border(color::BORDER_INTERACTIVE);
    w.active.fg_stroke = border(color::TEXT_ON_COLOR);
    w.open.bg_fill = color::FIELD_HOVER;
    w.open.weak_bg_fill = color::BUTTON_SECONDARY_HOVER;
    w.open.bg_stroke = border(color::BORDER_INTERACTIVE);
    w.open.fg_stroke = border(color::TEXT_PRIMARY);
    for s in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        s.corner_radius = radius::CONTROL;
        s.expansion = 0.0;
    }
    style.visuals = v;

    let sp = &mut style.spacing;
    sp.item_spacing = egui::vec2(space::S03, space::S02);
    // A one-line control is `CONTROL_XS` tall: the padding brings a text row
    // to just under it and `interact_size` (which buttons and combo boxes
    // both take as their minimum height) makes up the rest.  egui lays a
    // text row on whole pixels (13 px Plex: 16.9 → 17) and a button's frame
    // margin is whole pixels too, so the padding rounds down (3 px), never
    // up to a 25 px button.
    sp.button_padding = egui::vec2(
        space::S03,
        ((size::CONTROL_XS - font::BODY.row_height().ceil()) / 2.0).floor(),
    );
    sp.interact_size = egui::vec2(space::S08, size::CONTROL_XS);
    sp.icon_width = size::INDICATOR;
    sp.icon_width_inner = space::S03;
    sp.icon_spacing = space::S03;
    sp.indent = space::S05;
    sp.window_margin = egui::Margin::same(space::m(space::S05));
    sp.menu_margin = egui::Margin::symmetric(space::m(space::S03), space::m(space::S02));
    sp.menu_spacing = space::S01;
    sp.slider_rail_height = space::S02;
    sp.combo_height = size::MENU_MAX_HEIGHT;
    sp.scroll = egui::style::ScrollStyle::thin();
    sp.scroll.bar_width = space::S03;
    sp.scroll.floating_width = space::S01;

    style.text_styles = [
        (TextStyle::Small, font_id(&font::LABEL)),
        (TextStyle::Body, font_id(&font::BODY)),
        (TextStyle::Button, font_id(&font::BODY)),
        (TextStyle::Heading, font_id(&font::HEADING_02)),
        (TextStyle::Monospace, font_id(&font::MONO)),
    ]
    .into();
    style
}

/// Install the fonts and the style.  egui installs fonts at the start of the
/// next pass, so nothing in the frame that calls this may name
/// [`font::FAMILY_SEMIBOLD`] (`HEADING_01`, `HEADING_02`): call it from the
/// eframe creation context, or skip drawing that frame.
pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
    let s = style(&ctx.style());
    ctx.set_style(s);
}

/// A label in a type style and colour role (the one way screens should set
/// both).
pub fn text(style: &font::TypeStyle, text: impl Into<String>, color: Color32) -> RichText {
    style.rich(text).color(color)
}
