//! The UI font: the system face when the platform has one, the bundled
//! Inter otherwise (`ui::fonts`).  The machine is mocked ([`MockEnv`]), so
//! these run the same on CI; the last test rebuilds the real SF Pro when it
//! is present (macOS) and is a no-op elsewhere.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use openflume_app::ui::fonts::{self, BUNDLED_REGULAR, BUNDLED_SEMIBOLD, instance, system};
use owned_ttf_parser as ttf;

struct MockEnv {
    os: &'static str,
    files: BTreeMap<PathBuf, Vec<u8>>,
    vars: BTreeMap<&'static str, String>,
    fc: BTreeMap<&'static str, (PathBuf, u32)>,
}

impl MockEnv {
    fn new(os: &'static str) -> Self {
        Self {
            os,
            files: BTreeMap::new(),
            vars: BTreeMap::new(),
            fc: BTreeMap::new(),
        }
    }

    fn file(mut self, path: &str, bytes: &[u8]) -> Self {
        self.files.insert(PathBuf::from(path), bytes.to_vec());
        self
    }
}

impl system::Env for MockEnv {
    fn os(&self) -> &str {
        self.os
    }
    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        self.files.get(path).cloned()
    }
    fn var(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }
    fn fc_match(&self, pattern: &str) -> Option<(PathBuf, u32)> {
        self.fc.get(pattern).cloned()
    }
}

/// The face rebuilt for egui parses and maps the same characters.
fn maps(bytes: &[u8], index: u32, text: &str) -> bool {
    let face = ttf::Face::parse(bytes, index).expect("parses");
    text.chars().all(|c| face.glyph_index(c).is_some())
}

#[test]
fn macos_picks_sf_mono_and_refuses_a_regular_as_the_semibold() {
    // The bundled Regular stands in for the Apple files at Apple's paths.
    // SF Pro is variable (both weights from one file); a static regular at
    // that path cannot be the semibold, so the sans falls back (Helvetica
    // Neue absent too: the bundled Inter).
    let env = MockEnv::new("macos")
        .file("/System/Library/Fonts/SFNS.ttf", BUNDLED_REGULAR.1)
        .file("/System/Library/Fonts/SFNSMono.ttf", BUNDLED_REGULAR.1);
    let found = system::load(&env);
    assert!(found.sans.is_none());
    let m = found.mono.as_ref().expect("mono found");
    assert!(m.source.starts_with("SF Mono"), "{}", m.source);
    assert!(maps(&m.bytes, m.index, "let x = 0123456789;"));
    let defs = fonts::definitions(Some(&found));
    assert_eq!(defs.families[&egui::FontFamily::Monospace][0], m.key);
}

#[test]
fn macos_falls_back_to_menlo() {
    let env = MockEnv::new("macos").file("/System/Library/Fonts/Menlo.ttc", BUNDLED_REGULAR.1);
    let found = system::load(&env);
    assert!(found.mono.as_ref().unwrap().source.starts_with("Menlo"));
}

#[test]
fn windows_picks_segoe_ui_from_windir() {
    let mut env = MockEnv::new("windows")
        .file(r"D:\Win\Fonts\segoeui.ttf", BUNDLED_REGULAR.1)
        .file(r"D:\Win\Fonts\seguisb.ttf", BUNDLED_SEMIBOLD.1)
        .file(r"D:\Win\Fonts\CascadiaMono.ttf", BUNDLED_REGULAR.1);
    env.vars.insert("WINDIR", r"D:\Win".to_owned());
    // Paths are joined with the host separator; rebuild the keys the same way.
    env.files = env
        .files
        .into_iter()
        .map(|(p, b)| {
            let f = p.to_string_lossy().rsplit('\\').next().unwrap().to_owned();
            (Path::new(r"D:\Win").join("Fonts").join(f), b)
        })
        .collect();
    let found = system::load(&env);
    let (r, b) = found.sans.as_ref().expect("Segoe UI");
    assert!(maps(&r.bytes, r.index, "Pressure 0123456789 kPa"));
    let defs = fonts::definitions(Some(&found));
    assert_eq!(defs.families[&egui::FontFamily::Proportional][0], r.key);
    assert!(
        r.source.starts_with("Segoe UI (segoeui.ttf)"),
        "{}",
        r.source
    );
    assert!(
        b.source.starts_with("Segoe UI (seguisb.ttf)"),
        "{}",
        b.source
    );
    // No Consolas: the next mono candidate.
    assert!(
        found
            .mono
            .as_ref()
            .unwrap()
            .source
            .starts_with("Cascadia Mono")
    );
}

#[test]
fn linux_asks_fontconfig_and_walks_the_fallback_list() {
    let mut env = MockEnv::new("linux")
        .file(
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            BUNDLED_REGULAR.1,
        )
        .file(
            "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            BUNDLED_SEMIBOLD.1,
        );
    // `system-ui` names a file that is not there; the Noto match is.
    env.fc.insert(
        "system-ui:weight=regular",
        (PathBuf::from("/missing/Cantarell.otf"), 0),
    );
    env.fc.insert(
        "Noto Sans:weight=regular",
        (
            PathBuf::from("/usr/share/fonts/noto/NotoSans-Regular.ttf"),
            0,
        ),
    );
    env.fc.insert(
        "Noto Sans:weight=semibold",
        (
            PathBuf::from("/usr/share/fonts/noto/NotoSans-SemiBold.ttf"),
            0,
        ),
    );
    let found = system::load(&env);
    let (r, _) = found.sans.as_ref().expect("Noto Sans");
    assert!(r.source.starts_with("NotoSans-Regular"), "{}", r.source);
    assert!(found.mono.is_none(), "no monospace match: Hack stands in");
    let defs = fonts::definitions(Some(&found));
    assert_eq!(defs.families[&egui::FontFamily::Monospace][0], "Hack");
}

#[test]
fn fc_match_output_and_named_instance_indices_parse() {
    assert_eq!(
        system::parse_fc_match("/usr/share/fonts/c/Cantarell-VF.otf\n196608"),
        Some((PathBuf::from("/usr/share/fonts/c/Cantarell-VF.otf"), 0))
    );
    assert_eq!(system::parse_fc_match("\n0"), None);
}

#[test]
fn nothing_found_means_the_bundled_face() {
    let found = system::load(&MockEnv::new("macos"));
    assert!(found.sans.is_none() && found.mono.is_none());
    let defs = fonts::definitions(Some(&found));
    assert_eq!(
        defs.families[&egui::FontFamily::Proportional][0],
        openflume_app::ui::icons::FONT_NAME,
        "no system face: the icon font, then the bundled Inter"
    );
    assert_eq!(
        defs.families[&egui::FontFamily::Proportional][1],
        BUNDLED_REGULAR.0
    );
    assert_eq!(
        fonts::line_em(Some(&found)),
        fonts::BUNDLED_LINE_EM,
        "the bundled line box"
    );
}

#[test]
fn a_rebuilt_face_keeps_its_glyphs_advances_and_kerning() {
    let built = instance::instance(BUNDLED_REGULAR.1, 0, &[]).expect("rebuilds");
    let a = ttf::Face::parse(BUNDLED_REGULAR.1, 0).unwrap();
    let b = ttf::Face::parse(&built.bytes, 0).expect("the rebuilt face parses");
    for c in "AVTo0123456789.,µΔ→".chars() {
        let (ga, gb) = (a.glyph_index(c).unwrap(), b.glyph_index(c).unwrap());
        assert_eq!(
            a.glyph_hor_advance(ga),
            b.glyph_hor_advance(gb),
            "advance of {c:?}"
        );
        let (mut pa, mut pb) = (Bounds, Bounds);
        let ra = a.outline_glyph(ga, &mut pa);
        let rb = b.outline_glyph(gb, &mut pb);
        assert_eq!(ra, rb, "bounds of {c:?}");
    }
    assert!((built.line_em - fonts::BUNDLED_LINE_EM).abs() < 1e-6);
    assert!(instance::digits_are_tabular(&built.bytes, 0));
    let kern = |f: &ttf::Face<'_>, l: char, r: char| {
        let (l, r) = (f.glyph_index(l).unwrap(), f.glyph_index(r).unwrap());
        f.tables()
            .kern
            .and_then(|k| k.subtables.into_iter().find_map(|s| s.glyphs_kerning(l, r)))
    };
    assert!(kern(&a, 'T', 'o').is_some_and(|v| v < 0), "Inter kerns To");
    assert_eq!(kern(&a, 'T', 'o'), kern(&b, 'T', 'o'));
}

#[derive(Default)]
struct Bounds;
impl ttf::OutlineBuilder for Bounds {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// On a Mac, the real SF Pro: the Text optical size at Regular and
/// Semibold, tabular digits baked in, SF's kerning carried over.
#[test]
fn sf_pro_rebuilds_at_the_text_instance_when_present() {
    let env = system::RealEnv;
    if std::env::consts::OS != "macos" || !Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
        return;
    }
    let t0 = std::time::Instant::now();
    let found = system::load(&env);
    let elapsed = t0.elapsed();
    let (r, b) = found.sans.as_ref().expect("SF Pro");
    let width = |bytes: &[u8], s: &str| {
        let f = ttf::Face::parse(bytes, 0).unwrap();
        s.chars()
            .map(|c| u32::from(f.glyph_hor_advance(f.glyph_index(c).unwrap()).unwrap()))
            .sum::<u32>()
    };
    let s = "Pressure drop across the inlet valve";
    assert!(width(&b.bytes, s) > width(&r.bytes, s), "semibold is wider");
    assert!(instance::digits_are_tabular(&r.bytes, 0), "tnum baked");
    assert!(instance::digits_are_tabular(&b.bytes, 0), "tnum baked");
    // SF Pro's line box (1980 + 432) / 2048.
    assert!((r.line_em - 2412.0 / 2048.0).abs() < 0.01, "{}", r.line_em);
    let mono = found.mono.as_ref().expect("SF Mono");
    assert!(mono.source.starts_with("SF Mono"));
    eprintln!("system fonts loaded in {elapsed:?}: {}", found.describe());
}

/// The rebuilt-face cache is keyed by the font file's path, size and mtime
/// (and the instance): replacing the file, or asking for another weight,
/// misses the cache.
#[test]
fn the_font_cache_key_follows_the_file_and_the_instance() {
    let p = Path::new("/System/Library/Fonts/SFNS.ttf");
    let wght = |w: f32| [(*b"wght", w)];
    let k = system::cache_key(p, (100, 7), 0, &wght(400.0));
    assert_eq!(k, system::cache_key(p, (100, 7), 0, &wght(400.0)));
    assert_ne!(k, system::cache_key(p, (101, 7), 0, &wght(400.0)), "size");
    assert_ne!(k, system::cache_key(p, (100, 8), 0, &wght(400.0)), "mtime");
    assert_ne!(
        k,
        system::cache_key(Path::new("/x.ttf"), (100, 7), 0, &wght(400.0)),
        "path"
    );
    assert_ne!(
        k,
        system::cache_key(p, (100, 7), 0, &wght(590.0)),
        "instance"
    );
}

/// On a Mac the second load reads SF Pro's rebuilt faces from the cache
/// (the same bytes the rebuild wrote).
#[test]
fn sf_pro_rebuilds_once_then_loads_from_the_cache() {
    if std::env::consts::OS != "macos" || !Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
        return;
    }
    let first = system::load(&system::RealEnv);
    let t0 = std::time::Instant::now();
    let second = system::load(&system::RealEnv);
    let warm = t0.elapsed();
    let (a, b) = (first.sans.unwrap(), second.sans.unwrap());
    assert_eq!(a.0.bytes, b.0.bytes);
    assert_eq!(a.1.bytes, b.1.bytes);
    eprintln!("system fonts from the cache in {warm:?}");
}
