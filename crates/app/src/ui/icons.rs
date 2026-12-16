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
use crate::ui::tokens;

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
    Paste => CLIPBOARD_TEXT,
    OpenTab => ARROW_SQUARE_OUT,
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
    Map => MAP_TRIFOLD,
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
/// Edge of the small inline icon buttons (row actions).
pub const SMALL_BUTTON_SIZE: f32 = 20.0;

/// Run `add` with the tight padding icon buttons need (the default button
/// padding would make a glyph button wider than its square).  The padding is
/// swapped in place rather than through `Ui::scope`: a nested `Ui` cannot wrap,
/// and the toolbars of the Results tab are `horizontal_wrapped`.
fn compact<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let old = ui.spacing().button_padding;
    ui.spacing_mut().button_padding = egui::vec2(3.0, 3.0);
    let r = add(ui);
    ui.spacing_mut().button_padding = old;
    r
}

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

/// The accessible label of an icon control, from its tooltip: the part before
/// a `": "` or `" — "` explanation, without a trailing `(shortcut)`.
/// `"Reset zoom: back to the full range"` is found as "Reset zoom",
/// `"Undo (Ctrl/Cmd+Z)"` as "Undo".
pub fn accessible_label(tooltip: &str) -> &str {
    let head = tooltip
        .split_once(": ")
        .or_else(|| tooltip.split_once(" — "))
        .map_or(tooltip, |(h, _)| h);
    match head.rfind(" (") {
        Some(i) if head.ends_with(')') => &head[..i],
        _ => head,
    }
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
    let r = compact(ui, |ui| {
        ui.add(
            egui::Button::new(text)
                .min_size(egui::vec2(BUTTON_SIZE, BUTTON_SIZE))
                .frame_when_inactive(false),
        )
    });
    relabel(&r, WidgetType::Button, accessible_label(tooltip), None);
    tip(r, tooltip)
}

/// An icon button that can be switched off without a nested `Ui` (see
/// `compact`): when `enabled` is false it is dimmed and never reports a click.
pub fn icon_button_state(ui: &mut Ui, icon: Icon, tooltip: &str, enabled: bool) -> Response {
    let color = if enabled {
        theme::TEXT_1
    } else {
        theme::TEXT_3
    };
    let r = compact(ui, |ui| {
        ui.add(
            egui::Button::new(
                RichText::new(icon.glyph())
                    .font(icon_font(15.0))
                    .color(color),
            )
            .min_size(egui::vec2(BUTTON_SIZE, BUTTON_SIZE))
            .frame_when_inactive(false)
            .sense(if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            }),
        )
    });
    relabel(&r, WidgetType::Button, accessible_label(tooltip), None);
    r.on_hover_text(tooltip)
}

/// A small inline icon button for rows (remove, locate, rename).
pub fn icon_button_small(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let r = compact(ui, |ui| {
        ui.add(
            egui::Button::new(
                RichText::new(icon.glyph())
                    .font(icon_font(13.0))
                    .color(theme::TEXT_2),
            )
            .min_size(egui::vec2(SMALL_BUTTON_SIZE, SMALL_BUTTON_SIZE))
            .frame_when_inactive(false),
        )
    });
    relabel(&r, WidgetType::Button, accessible_label(tooltip), None);
    tip(r, tooltip)
}

/// A pressed / unpressed icon button (a tool mode, a visibility toggle).
/// Returns the response; the caller flips its own state on `clicked()`.
pub fn icon_toggle(ui: &mut Ui, icon: Icon, on: bool, tooltip: &str) -> Response {
    let color = if on {
        tokens::color::TEXT_ON_HIGHLIGHT
    } else {
        theme::TEXT_2
    };
    let mut b = egui::Button::new(
        RichText::new(icon.glyph())
            .font(icon_font(15.0))
            .color(color),
    )
    .min_size(egui::vec2(BUTTON_SIZE, BUTTON_SIZE))
    // A pressed toggle keeps its frame (the accent fill) when not hovered,
    // or "on" would only show as a slightly brighter glyph.
    .frame_when_inactive(on);
    if on {
        b = b.fill(tokens::color::HIGHLIGHT).stroke(egui::Stroke::NONE);
    }
    let r = compact(ui, |ui| ui.add(b));
    relabel(&r, WidgetType::Button, accessible_label(tooltip), Some(on));
    tip(r, tooltip)
}

/// A show / hide row: an eye (shown) or a crossed-out eye (hidden) and the
/// name of what it hides, dimmed while hidden.  The accessible label and the
/// tooltip are the action: "Hide fluid nodes" / "Show fluid nodes".  The
/// caller flips its own state on `clicked()`.
pub fn eye_toggle(ui: &mut Ui, shown: bool, label: &str) -> Response {
    use egui::text::{LayoutJob, TextFormat};
    let (icon, icon_color, text_color) = if shown {
        (Icon::Eye, theme::TEXT_1, theme::TEXT_1)
    } else {
        (Icon::EyeOff, theme::TEXT_3, theme::TEXT_3)
    };
    let body = egui::TextStyle::Button.resolve(ui.style());
    let mut job = LayoutJob::default();
    job.append(
        icon.glyph(),
        0.0,
        TextFormat::simple(icon_font(body.size + 1.0), icon_color),
    );
    job.append(label, 8.0, TextFormat::simple(body, text_color));
    let r = ui.add(egui::Button::new(job).frame_when_inactive(false));
    let action = format!(
        "{} {}",
        if shown { "Hide" } else { "Show" },
        label.to_lowercase()
    );
    relabel(&r, WidgetType::Button, &action, None);
    tip(r, &action)
}

/// A button with a leading icon and a text label.  The accessible label is just
/// `text`, so tests and screen readers see "Save", not "`<glyph>  Save`".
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

/// An icon button that opens a menu or popover.  `keep_open` keeps the popup
/// open while the user clicks inside it (sliders, check lists); otherwise a
/// click on an entry closes it like a normal menu.
pub fn icon_menu<R>(
    ui: &mut Ui,
    icon: Icon,
    tooltip: &str,
    keep_open: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Response {
    use egui::PopupCloseBehavior;
    use egui::containers::menu::{MenuButton, MenuConfig};
    let mut config = MenuConfig::new();
    if keep_open {
        config = config.close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    }
    let button = egui::Button::new(
        RichText::new(icon.glyph())
            .font(icon_font(15.0))
            .color(theme::TEXT_1),
    )
    .min_size(egui::vec2(BUTTON_SIZE, BUTTON_SIZE))
    .frame_when_inactive(false);
    let (r, _) = compact(ui, |ui| {
        MenuButton::from_button(button)
            .config(config)
            .ui(ui, add_contents)
    });
    relabel(&r, WidgetType::Button, accessible_label(tooltip), None);
    tip(r, tooltip)
}

/// A text menu button with a leading icon (`Examples`, `Export`).
pub fn icon_text_menu<R>(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let r = ui.menu_button(icon.with(text), add_contents).response;
    relabel(&r, WidgetType::Button, text, None);
    r
}

/// A series swatch: a short solid or dashed line (a hollow dash when the
/// series is hidden).  Returns the allocated response.
pub fn swatch(ui: &mut Ui, color: Color32, dashed: bool, hidden: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(20.0, 12.0), egui::Sense::hover());
    let y = rect.center().y;
    let (x0, x1) = (rect.left() + 1.0, rect.right() - 1.0);
    let color = if hidden { theme::TEXT_3 } else { color };
    let stroke = egui::Stroke::new(if hidden { 1.2_f32 } else { 2.6_f32 }, color);
    if dashed {
        let n = 3;
        let seg = (x1 - x0) / (n as f32 * 2.0 - 1.0);
        for i in 0..n {
            let a = x0 + seg * (2 * i) as f32;
            ui.painter()
                .line_segment([egui::pos2(a, y), egui::pos2(a + seg, y)], stroke);
        }
    } else {
        ui.painter()
            .line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::accessible_label;

    #[test]
    fn labels_drop_the_explanation_and_the_shortcut() {
        assert_eq!(
            accessible_label("Reset zoom: back to the full range"),
            "Reset zoom"
        );
        assert_eq!(accessible_label("Undo (Ctrl/Cmd+Z)"), "Undo");
        assert_eq!(
            accessible_label("Docs — open the documentation site"),
            "Docs"
        );
        assert_eq!(accessible_label("Show all"), "Show all");
        assert_eq!(accessible_label("Zoom in (x)"), "Zoom in");
        assert_eq!(
            accessible_label("Cursor to the first sample (Home)"),
            "Cursor to the first sample"
        );
    }
}
