//! The UI typeface: the platform's own UI font, read from the user's system
//! at startup, and one bundled fallback for the web build and for a system
//! without one.  Nothing from Apple or Microsoft is bundled.
//!
//! | Platform | Sans (regular, semibold) | Mono |
//! | --- | --- | --- |
//! | macOS | SF Pro (`SFNS.ttf`, variable: Text optical size, wght 400 / Semibold), else Helvetica Neue | SF Mono (`SFNSMono.ttf`), else Menlo |
//! | Windows | Segoe UI (`segoeui.ttf`, `seguisb.ttf`) | Consolas, else Cascadia Mono |
//! | Linux | `fc-match system-ui` / `sans-serif` (weight 400, 600), else Cantarell, Noto Sans, DejaVu Sans | `fc-match monospace`, else Noto Sans Mono, DejaVu Sans Mono |
//! | web, or none found | Inter 4.1 (bundled subset, OFL) | egui's Hack |
//!
//! egui draws a variable font at its default instance and shapes with the
//! default OpenType features (no tabular figures), so a system face is
//! rebuilt in memory at the wanted instance with tabular figures and ASCII
//! kerning ([`instance`]); a static face with tabular digits is used as is.
//! The chain of every family is: the primary face, the icon font, the
//! bundled Inter, [`FALLBACK_FONTS`] (Noto Sans symbols), egui's faces.
//! The rationale is in `docs/dev/design-system.md` §3.

#[cfg(not(target_arch = "wasm32"))]
pub mod instance;
#[cfg(not(target_arch = "wasm32"))]
pub mod system;

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

use super::tokens::font;

/// The bundled fallback face: Inter 4.1 Regular and SemiBold (SIL OFL 1.1,
/// no Reserved Font Name, `assets/fonts/LICENSE-inter.txt`), subset with
/// `tnum` baked in and ASCII kerning as a `kern` table by
/// `assets/fonts/fetch-fonts.py`.
pub const BUNDLED_REGULAR: (&str, &[u8]) = (
    "inter-regular",
    include_bytes!("../../../assets/fonts/inter-regular.ttf"),
);
pub const BUNDLED_SEMIBOLD: (&str, &[u8]) = (
    "inter-semibold",
    include_bytes!("../../../assets/fonts/inter-semibold.ttf"),
);
/// Inter's line box, `(ascender − descender) / em` = (1984 + 494) / 2048,
/// as egui lays one line out.
pub const BUNDLED_LINE_EM: f32 = 2478.0 / 2048.0;

/// Fallback faces, in order, for characters the primary faces lack (`ˣ`,
/// `⋯`, ṁ, math operators).  Noto Sans Regular (SIL OFL 1.1,
/// `assets/fonts/LICENSE-noto-sans.txt`), subset to whole Unicode blocks
/// by `assets/fonts/subset-fallback.py`.  `tests/glyph_coverage.rs` fails
/// when any character the UI shows has no glyph in the chain.
pub const FALLBACK_FONTS: &[(&str, &[u8])] = &[(
    "noto-sans-fallback",
    include_bytes!("../../../assets/fonts/noto-sans-fallback.ttf"),
)];

/// egui's bundled faces, last: Hack (the monospace fallback, and the
/// geometric shapes ▲ ● ▾ Noto Sans lacks), then Ubuntu and the emoji faces.
pub const EGUI_FALLBACKS: [&str; 4] = [
    "Hack",
    "Ubuntu-Light",
    "NotoEmoji-Regular",
    "emoji-icon-font",
];

/// One face ready for egui.
#[derive(Clone)]
pub struct Face {
    /// The font-data key, e.g. `system-sans-regular`.
    pub key: &'static str,
    /// What was loaded, for the About box and the logs (`SF Pro (SFNS.ttf)`).
    pub source: String,
    pub bytes: Arc<Vec<u8>>,
    /// The face index in a collection (0 for a rebuilt face).
    pub index: u32,
    /// Its line box per em, as egui lays out a line.
    pub line_em: f32,
}

/// The faces found on this system.  `sans` holds both weights or neither:
/// a regular from one family beside a semibold from another would not set
/// as one typeface.
#[derive(Clone, Default)]
pub struct SystemFonts {
    pub sans: Option<(Face, Face)>,
    pub mono: Option<Face>,
}

impl SystemFonts {
    /// A short description for the About box: `SF Pro, SF Mono`.
    pub fn describe(&self) -> String {
        let sans = self
            .sans
            .as_ref()
            .map_or_else(|| "Inter (bundled)".to_owned(), |(r, _)| r.source.clone());
        let mono = self
            .mono
            .as_ref()
            .map_or_else(|| "Hack (bundled)".to_owned(), |m| m.source.clone());
        format!("{sans}; {mono}")
    }
}

/// The line box per em of the sans face in use (system or bundled).
pub fn line_em(system: Option<&SystemFonts>) -> f32 {
    system
        .and_then(|s| s.sans.as_ref())
        .map_or(BUNDLED_LINE_EM, |(r, _)| r.line_em)
}

/// The font definitions: each family's primary face (the system's, or the
/// bundled Inter / egui's Hack), then the icon font, Inter, the Noto
/// symbol fallback and egui's faces.
pub fn definitions(system: Option<&SystemFonts>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |key: &str, data: FontData| {
        fonts.font_data.insert(key.to_owned(), Arc::new(data));
    };
    add(
        super::icons::FONT_NAME,
        FontData::from_static(super::icons::FONT_BYTES),
    );
    for (key, bytes) in [BUNDLED_REGULAR, BUNDLED_SEMIBOLD]
        .iter()
        .chain(FALLBACK_FONTS)
    {
        add(key, FontData::from_static(bytes));
    }
    let owned = |f: &Face| {
        let mut d = FontData::from_owned(f.bytes.as_ref().clone());
        d.index = f.index;
        d
    };
    let sans = system.and_then(|s| s.sans.as_ref());
    let mono = system.and_then(|s| s.mono.as_ref());
    if let Some((r, b)) = sans {
        add(r.key, owned(r));
        add(b.key, owned(b));
    }
    if let Some(m) = mono {
        add(m.key, owned(m));
    }
    let chain = |primary: Option<&str>, bundled: &str| {
        primary
            .into_iter()
            .chain([super::icons::FONT_NAME, bundled])
            .chain(FALLBACK_FONTS.iter().map(|(n, _)| *n))
            .chain(EGUI_FALLBACKS)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let regular = chain(sans.map(|(r, _)| r.key), BUNDLED_REGULAR.0);
    let semibold = chain(sans.map(|(_, b)| b.key), BUNDLED_SEMIBOLD.0);
    // Code without a system mono face sets in egui's Hack (first of
    // EGUI_FALLBACKS); the icon font and Inter still come first for the
    // symbols Hack lacks.
    let mut monospace = chain(mono.map(|m| m.key), BUNDLED_REGULAR.0);
    if mono.is_none() {
        monospace.retain(|n| n != "Hack");
        monospace.insert(0, "Hack".to_owned());
    }
    fonts.families.insert(FontFamily::Proportional, regular);
    fonts
        .families
        .insert(FontFamily::Name(font::FAMILY_SEMIBOLD.into()), semibold);
    fonts.families.insert(FontFamily::Monospace, monospace);
    fonts
}

static SYSTEM: std::sync::OnceLock<Option<SystemFonts>> = std::sync::OnceLock::new();

/// Use the platform's UI font from now on (the native app calls this at
/// startup; tests and the headless renders keep the bundled face, so their
/// output does not depend on the machine).  Loading reads and rebuilds a few
/// font files (tens of milliseconds); it happens once.
pub fn use_system_fonts() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = SYSTEM.get_or_init(|| {
            let found = system::load(&system::RealEnv);
            log_found(&found);
            Some(found)
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn log_found(found: &SystemFonts) {
    if std::env::var_os("OPENFLUME_FONT_LOG").is_some() {
        eprintln!("openflume: UI fonts: {}", found.describe());
    }
}

/// The system faces, when [`use_system_fonts`] was called and found some.
pub fn system() -> Option<&'static SystemFonts> {
    SYSTEM.get().and_then(Option::as_ref)
}
