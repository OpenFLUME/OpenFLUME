//! The icon set: a named [`Icon`] enum over a subsetted Phosphor font, and the
//! three button helpers every panel uses (`icon_button`, `icon_toggle`,
//! `icon_text_button`).
//!
//! egui's bundled fonts lack most symbols, so icons come from the Phosphor
//! "Regular" font (MIT, <https://phosphoricons.com>; the glyph names and
//! codepoints are those of the `egui-phosphor` crate).  The embedded font is a
//! SUBSET holding only the glyphs named below (about 20 KiB instead of
//! 480 KiB): after adding an icon here run `assets/fonts/subset-icons.py`.
//! `tests/icons.rs` fails when a glyph is missing from the subset.
//!
//! Accessibility: an icon is a private-use codepoint, which a screen reader
//! (and the `egui_kittest` queries the smoke tests use) would read as nothing.
//! Every helper therefore overrides the widget's accessible label with the
//! tooltip / text it was given, so a control is found by what it does.

use egui::{Align2, Color32, FontFamily, FontId, Response, RichText, Ui, WidgetInfo, WidgetType};

use crate::ui::theme;

/// The subsetted Phosphor Regular font (see the module note).
pub const FONT_BYTES: &[u8] = include_bytes!("../../assets/fonts/phosphor-subset.ttf");
/// The name the font is registered under in `egui::FontDefinitions`.
pub const FONT_NAME: &str = "phosphor-subset";

macro_rules! icons {
    ($($name:ident => $glyph:ident),* $(,)?) => {
        /// A named glyph of the icon font.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon { $($name),* }

        impl Icon {
            /// Every icon, for the font-coverage test.
            pub const ALL: &'static [Icon] = &[$(Icon::$name),*];

            /// The glyph as a one-character string.
            pub const fn glyph(self) -> &'static str {
                match self { $(Icon::$name => egui_phosphor::regular::$glyph),* }
            }
        }
    };
}

icons! {
    // file and document
    New => FILE_PLUS,
    Save => FLOPPY_DISK,
    Open => FOLDER_OPEN,
    Undo => ARROW_COUNTER_CLOCKWISE,
    Redo => ARROW_CLOCKWISE,
    Examples => BOOKS,
    Docs => BOOK_OPEN,
    Commands => COMMAND,
    Download => DOWNLOAD_SIMPLE,
    Upload => UPLOAD_SIMPLE,
    Csv => FILE_CSV,
    Svg => FILE_SVG,
    Copy => COPY,
    Table => TABLE,
    Text => FILE_TEXT,
    // run
    Play => PLAY,
    Pause => PAUSE,
    Stop => STOP,
    Rerun => ARROWS_CLOCKWISE,
    StepBack => SKIP_BACK,
    StepForward => SKIP_FORWARD,
    CaretLeft => CARET_LEFT,
    CaretRight => CARET_RIGHT,
    Lightning => LIGHTNING,
    Clock => CLOCK,
    // edit
    Add => PLUS,
    Remove => MINUS,
    Close => X,
    Delete => TRASH,
    Rename => PENCIL_SIMPLE,
    Duplicate => COPY,
    Check => CHECK,
    More => DOTS_THREE,
    Refresh => ARROWS_CLOCKWISE,
    Pin => PUSH_PIN,
    Link => LINK,
    // view
    Eye => EYE,
    EyeOff => EYE_SLASH,
    Locate => TARGET,
    Crosshair => CROSSHAIR,
    Fit => ARROWS_OUT,
    ZoomIn => MAGNIFYING_GLASS_PLUS,
    ZoomOut => MAGNIFYING_GLASS_MINUS,
    Pan => HAND,
    BoxZoom => SELECTION,
    Search => MAGNIFYING_GLASS,
    Filter => FUNNEL,
    Sort => SORT_ASCENDING,
    Settings => GEAR,
    Sliders => SLIDERS_HORIZONTAL,
    Sidebar => SIDEBAR_SIMPLE,
    Cube => CUBE,
    Grid => GRID_FOUR,
    Palette => PALETTE,
    // charts
    Chart => CHART_LINE,
    ChartUp => CHART_LINE_UP,
    ChartBars => CHART_BAR,
    Stack => STACK,
    Compare => GIT_DIFF,
    Axes => ARROWS_LEFT_RIGHT,
    Ruler => RULER,
    Logarithm => WAVEFORM,
    Thermometer => THERMOMETER,
    Drop => DROP,
    Pipe => LINE_SEGMENT,
    Tree => TREE_STRUCTURE,
    // status
    Warning => WARNING,
    Info => INFO,
    Ok => CHECK_CIRCLE,
    Error => X_CIRCLE,
    CaretDown => CARET_DOWN,
    Note => NOTE,
    Flask => FLASK,
    Wrench => WRENCH,
    Code => CODE,
    Package => PACKAGE,
    List => LIST_BULLETS,
}

impl Icon {
    /// The icon as text at the surrounding size.
    pub fn text(self) -> RichText {
        RichText::new(self.glyph())
    }

    /// The icon followed by a label, as one string (menu entries, headers).
    pub fn with(self, label: &str) -> String {
        format!("{}  {label}", self.glyph())
    }
}

/// Edge of the square icon-only buttons.
pub const BUTTON_SIZE: f32 = 24.0;

fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Replace the accessible label (and role) of a button whose visible content is
/// a glyph.  The label is what `egui_kittest` and screen readers find it by.
pub fn relabel(r: &Response, typ: WidgetType, label: &str, selected: Option<bool>) {
    let enabled = r.enabled();
    r.widget_info(|| match selected {
        Some(s) => WidgetInfo::selected(typ, enabled, s, label),
        None => WidgetInfo::labeled(typ, enabled, label),
    });
}

fn tip(r: Response, tooltip: &str) -> Response {
    if r.enabled() {
        r.on_hover_text(tooltip)
    } else {
        r.on_disabled_hover_text(tooltip)
    }
}

/// A square, frameless-until-hovered icon button.  `tooltip` is the hover text
/// AND the accessible label.
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    icon_button_colored(ui, icon, tooltip, None)
}

/// [`icon_button`] with an explicit glyph colour (destructive or accent actions).
pub fn icon_button_colored(
    ui: &mut Ui,
    icon: Icon,
    tooltip: &str,
    color: Option<Color32>,
) -> Response {
    let mut text = RichText::new(icon.glyph()).font(icon_font(15.0));
    if let Some(c) = color {
        text = text.color(c);
    }
    let r = ui.add(
        egui::Button::new(text)
            .min_size(egui::vec2(BUTTON_SIZE, BUTTON_SIZE))
            .frame_when_inactive(false),
    );
    relabel(&r, WidgetType::Button, tooltip, None);
    tip(r, tooltip)
}

/// A small inline icon button for rows (remove, locate, rename).
pub fn icon_button_small(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let r = ui.add(
        egui::Button::new(
            RichText::new(icon.glyph())
                .font(icon_font(13.0))
                .color(theme::TEXT_2),
        )
        .min_size(egui::vec2(BUTTON_SIZE - 6.0, BUTTON_SIZE - 6.0))
        .frame_when_inactive(false),
    );
    relabel(&r, WidgetType::Button, tooltip, None);
    tip(r, tooltip)
}

/// A pressed / unpressed icon button (a tool mode, a visibility toggle).
/// Returns the response; the caller flips its own state on `clicked()`.
pub fn icon_toggle(ui: &mut Ui, icon: Icon, on: bool, tooltip: &str) -> Response {
    let color = if on { theme::TEXT_1 } else { theme::TEXT_2 };
    let mut b = egui::Button::new(
        RichText::new(icon.glyph())
            .font(icon_font(15.0))
            .color(color),
    )
    .min_size(egui::vec2(BUTTON_SIZE, BUTTON_SIZE))
    .frame_when_inactive(false);
    if on {
        b = b
            .fill(theme::with_alpha(theme::ACCENT, 110))
            .stroke(theme::stroke(1.0, theme::LINE_FOCUS));
    }
    let r = ui.add(b);
    relabel(&r, WidgetType::Button, tooltip, Some(on));
    tip(r, tooltip)
}

/// A button with a leading icon and a text label.  The accessible label is just
/// `text`, so tests and screen readers see "Save", not "<glyph>  Save".
pub fn icon_text_button(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    icon_text_button_with(ui, icon, text, None, None)
}

/// [`icon_text_button`] with a fill (the primary action) and a text colour.
pub fn icon_text_button_with(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    fill: Option<Color32>,
    color: Option<Color32>,
) -> Response {
    let mut rt = RichText::new(format!("{}  {text}", icon.glyph()));
    if let Some(c) = color {
        rt = rt.color(c);
    }
    if fill.is_some() {
        rt = rt.strong();
    }
    let mut b = egui::Button::new(rt);
    if let Some(f) = fill {
        b = b.fill(f);
    }
    let r = ui.add(b);
    relabel(&r, WidgetType::Button, text, None);
    r
}

/// An icon followed by text in one label (section headers, banners).
pub fn icon_label(ui: &mut Ui, icon: Icon, text: impl Into<String>, color: Color32) -> Response {
    ui.label(RichText::new(format!("{}  {}", icon.glyph(), text.into())).color(color))
}

/// Paint an icon centred in `rect` (custom widgets, canvas overlays).
pub fn paint(ui: &Ui, rect: egui::Rect, icon: Icon, size: f32, color: Color32) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon.glyph(),
        icon_font(size),
        color,
    );
}

/// A selectable label (tab strips, option lists) with a leading icon.  The
/// accessible label is just `text`.
pub fn icon_selectable(ui: &mut Ui, icon: Icon, selected: bool, text: &str) -> Response {
    let r = ui.selectable_label(selected, icon.with(text));
    relabel(&r, WidgetType::SelectableLabel, text, Some(selected));
    r
}
