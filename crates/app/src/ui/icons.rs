//! The icon set: a named [`Icon`] enum over a subsetted Phosphor font, and the
//! button helpers every panel uses (`icon_button`, `icon_toggle`,
//! `icon_text_button`), which draw the design system's components
//! (`ui::components`).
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

use egui::{Align2, Color32, Response, RichText, Ui, WidgetInfo, WidgetType};

use crate::ui::components::{self, ButtonKind, ControlSize};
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

/// Edge of the square icon-only buttons (`size::CONTROL_XS`).
pub const BUTTON_SIZE: f32 = tokens::size::CONTROL_XS;
/// Edge of the inline icon buttons of rows: the same XS square (the design
/// system has two control heights, and a row is XS tall).
pub const SMALL_BUTTON_SIZE: f32 = tokens::size::CONTROL_XS;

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

/// A square ghost icon button (`components::icon_button`, XS).  `tooltip` is
/// the hover text AND the accessible label.
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    components::icon_button(ui, ControlSize::Xs, icon, tooltip)
}

/// [`icon_button`] for a destructive row action: the glyph in the danger
/// text role.
pub fn icon_button_danger(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    components::icon_button_danger(ui, ControlSize::Xs, icon, tooltip)
}

/// An icon button that can be switched off without a nested `Ui`: when
/// `enabled` is false it is dimmed and never reports a click.
pub fn icon_button_state(ui: &mut Ui, icon: Icon, tooltip: &str, enabled: bool) -> Response {
    components::icon_button_enabled(ui, ControlSize::Xs, icon, tooltip, enabled)
}

/// The inline icon button of a row (remove, locate, rename): an XS ghost
/// square, like [`icon_button`].
pub fn icon_button_small(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    components::icon_button(ui, ControlSize::Xs, icon, tooltip)
}

/// A pressed / unpressed icon button (a tool mode, a view toggle).
/// Returns the response; the caller flips its own state on `clicked()`.
pub fn icon_toggle(ui: &mut Ui, icon: Icon, on: bool, tooltip: &str) -> Response {
    components::icon_toggle(ui, ControlSize::Xs, icon, on, tooltip)
}

/// A show / hide row: an eye (shown) or a crossed-out eye (hidden) and the
/// name of what it hides, dimmed while hidden.  The accessible label and the
/// tooltip are the action: "Hide fluid nodes" / "Show fluid nodes".  The
/// caller flips its own state on `clicked()`.
pub fn eye_toggle(ui: &mut Ui, shown: bool, label: &str) -> Response {
    use egui::text::{LayoutJob, TextFormat};
    use tokens::{color, font, size, space};
    let (icon, icon_color, text_color) = if shown {
        (Icon::Eye, color::ICON_PRIMARY, color::TEXT_PRIMARY)
    } else {
        (Icon::EyeOff, color::TEXT_HELPER, color::TEXT_HELPER)
    };
    let mut job = LayoutJob::default();
    job.append(
        icon.glyph(),
        0.0,
        TextFormat::simple(font::icon(size::ICON), icon_color),
    );
    job.append(
        label,
        space::S03,
        TextFormat::simple(font::BODY.font_id(), text_color),
    );
    let r = ui.add(egui::Button::new(job).frame_when_inactive(false));
    let action = format!(
        "{} {}",
        if shown { "Hide" } else { "Show" },
        label.to_lowercase()
    );
    relabel(&r, WidgetType::Button, &action, None);
    tip(r, &action)
}

/// A ghost button with a leading icon and a text label (toolbar, row and
/// inline actions).  The accessible label is just `text`, so tests and screen
/// readers see "Save", not "`<glyph>  Save`".
pub fn icon_text_button(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    components::button(ui, ButtonKind::Ghost, ControlSize::Xs, Some(icon), text)
}

/// [`icon_text_button`] in another kind: `Primary` for the one main action
/// of a view or dialog, `Secondary` beside it, `DangerGhost` for an inline
/// destructive action.
pub fn icon_text_button_kind(ui: &mut Ui, kind: ButtonKind, icon: Icon, text: &str) -> Response {
    components::button(ui, kind, ControlSize::Xs, Some(icon), text)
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
        tokens::font::icon(size),
        color,
    );
}

/// A selectable label (option lists) with a leading icon.  The accessible
/// label is just `text`.
pub fn icon_selectable(ui: &mut Ui, icon: Icon, selected: bool, text: &str) -> Response {
    components::chip(ui, selected, Some(icon), text)
}

/// The ghost icon button of a menu or popover.
fn menu_icon_button(icon: Icon) -> egui::Button<'static> {
    use tokens::{color, font, size};
    egui::Button::new(
        RichText::new(icon.glyph())
            .font(font::icon(size::ICON))
            .color(color::ICON_PRIMARY),
    )
    .min_size(egui::Vec2::splat(BUTTON_SIZE))
    .frame_when_inactive(false)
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
    let (r, _) = square_padding(ui, |ui| {
        MenuButton::from_button(menu_icon_button(icon))
            .config(config)
            .ui(ui, add_contents)
    });
    relabel(&r, WidgetType::Button, accessible_label(tooltip), None);
    tip(r, tooltip)
}

/// Run `add` with a button padding that keeps a glyph button square (the
/// text padding would widen it).  Swapped in place rather than through
/// `Ui::scope`: a nested `Ui` cannot wrap, and the Results toolbars are
/// `horizontal_wrapped`.
fn square_padding<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    use tokens::size;
    let old = ui.spacing().button_padding;
    let pad = (BUTTON_SIZE - size::ICON) / 2.0;
    ui.spacing_mut().button_padding = egui::Vec2::splat(pad);
    let r = add(ui);
    ui.spacing_mut().button_padding = old;
    r
}

/// A ghost text menu button with a leading icon (`Examples`, `Export`).
pub fn icon_text_menu<R>(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Response {
    use egui::containers::menu::MenuButton;
    let b = egui::Button::new(tokens::font::BODY.rich(icon.with(text))).frame_when_inactive(false);
    let (r, _) = MenuButton::from_button(b).ui(ui, add_contents);
    relabel(&r, WidgetType::Button, text, None);
    r
}

/// A series swatch: a short solid or dashed line (a thin muted line when the
/// series is hidden).  Returns the allocated response.
pub fn swatch(ui: &mut Ui, color: Color32, dashed: bool, hidden: bool) -> Response {
    use tokens::{size, space, stroke};
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(size::ICON + space::S02, space::S04),
        egui::Sense::hover(),
    );
    let y = rect.center().y;
    let (x0, x1) = (
        rect.left() + space::S01 / 2.0,
        rect.right() - space::S01 / 2.0,
    );
    let color = if hidden {
        tokens::color::TEXT_HELPER
    } else {
        color
    };
    let stroke = egui::Stroke::new(
        if hidden {
            stroke::BORDER
        } else {
            stroke::FOCUS
        },
        color,
    );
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
