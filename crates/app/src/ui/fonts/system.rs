//! Finding the platform's UI font: fixed paths on macOS and Windows,
//! fontconfig on Linux, each with a fallback list.  The file system and
//! `fc-match` are behind [`Env`] so the choice is testable without the
//! fonts (`tests/system_fonts.rs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use owned_ttf_parser as ttf;

use super::{Face, SystemFonts, instance};

/// What the loader needs from the machine.
pub trait Env {
    /// The operating system (`std::env::consts::OS`).
    fn os(&self) -> &str;
    /// A font file's bytes, if it exists and can be read.
    fn read(&self, path: &Path) -> Option<Vec<u8>>;
    /// An environment variable.
    fn var(&self, name: &str) -> Option<String>;
    /// `fc-match -f '%{file}\n%{index}' <pattern>`: the matched file and
    /// face index.
    fn fc_match(&self, pattern: &str) -> Option<(PathBuf, u32)>;
    /// A file's size and modification time (seconds), the cache's stamp.
    fn stamp(&self, _path: &Path) -> Option<(u64, u64)> {
        None
    }
    /// A rebuilt face cached under `key`, if any.
    fn cache_get(&self, _key: &str) -> Option<Vec<u8>> {
        None
    }
    /// Cache a rebuilt face under `key` (best effort).
    fn cache_put(&self, _key: &str, _bytes: &[u8]) {}
}

/// Bump when the rebuild's output changes, so old cache entries are not read.
pub const CACHE_VERSION: u32 = 1;

/// The cache key of a rebuilt face: the file's path, size and mtime, the
/// face index, the coordinates and [`CACHE_VERSION`].
pub fn cache_key(path: &Path, stamp: (u64, u64), index: u32, coords: &[([u8; 4], f32)]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(format!(
        "v{CACHE_VERSION}|{}|{}|{}|{index}",
        path.display(),
        stamp.0,
        stamp.1
    ));
    for (tag, v) in coords {
        h.update(tag);
        h.update(v.to_le_bytes());
    }
    h.finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The real machine.
pub struct RealEnv;

impl Env for RealEnv {
    fn os(&self) -> &str {
        std::env::consts::OS
    }

    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }

    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn stamp(&self, path: &Path) -> Option<(u64, u64)> {
        let m = std::fs::metadata(path).ok()?;
        let mtime = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Some((m.len(), mtime))
    }

    fn cache_get(&self, key: &str) -> Option<Vec<u8>> {
        std::fs::read(cache_dir()?.join(format!("{key}.ttf"))).ok()
    }

    fn cache_put(&self, key: &str, bytes: &[u8]) {
        if let Some(dir) = cache_dir()
            && std::fs::create_dir_all(&dir).is_ok()
        {
            // Write then rename, so a crash never leaves half a font.
            let tmp = dir.join(format!("{key}.tmp"));
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join(format!("{key}.ttf")));
            }
        }
    }

    fn fc_match(&self, pattern: &str) -> Option<(PathBuf, u32)> {
        let out = run_with_timeout(
            std::process::Command::new("fc-match")
                .args(["-f", "%{file}\n%{index}", pattern])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
            Duration::from_secs(2),
        )?;
        parse_fc_match(&out)
    }
}

/// `<platform cache dir>/openflume/fonts` (`~/Library/Caches` on macOS,
/// `%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` on Linux).
fn cache_dir() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("openflume").join("fonts"))
}

/// `fc-match`'s `file\nindex` output.  The index's high 16 bits name a
/// variable font's named instance; we pick the instance ourselves.
pub fn parse_fc_match(out: &str) -> Option<(PathBuf, u32)> {
    let mut lines = out.lines();
    let file = lines.next()?.trim();
    if file.is_empty() {
        return None;
    }
    let index = lines
        .next()
        .and_then(|i| i.trim().parse::<u32>().ok())
        .unwrap_or(0);
    Some((PathBuf::from(file), index & 0xffff))
}

/// Run a command, giving up (and killing it) after `timeout`: a wedged
/// fontconfig cache must not hold up the window.
fn run_with_timeout(cmd: &mut std::process::Command, timeout: Duration) -> Option<String> {
    let mut child = cmd.stdout(std::process::Stdio::piped()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    Some(out)
}

/// One candidate: a file (or fontconfig pattern), the face index, and a
/// display name.
#[derive(Clone, Debug)]
enum Source {
    File(PathBuf, &'static str),
    Fontconfig(&'static str),
}

/// The weight each role wants (OpenType `wght`).
const REGULAR: f32 = 400.0;
const SEMIBOLD: f32 = 600.0;
/// The optical size UI text is drawn at (13 px body; SF Pro's axis starts
/// at 17, its Text cut).
const TEXT_OPTICAL_SIZE: f32 = 13.0;

struct Candidates {
    regular: Vec<Source>,
    semibold: Vec<Source>,
    mono: Vec<Source>,
}

fn candidates(env: &dyn Env) -> Candidates {
    let file = |p: &str, name| Source::File(PathBuf::from(p), name);
    match env.os() {
        "macos" => {
            let sf = || file("/System/Library/Fonts/SFNS.ttf", "SF Pro");
            let hn = || file("/System/Library/Fonts/HelveticaNeue.ttc", "Helvetica Neue");
            Candidates {
                regular: vec![sf(), hn()],
                semibold: vec![sf(), hn()],
                mono: vec![
                    file("/System/Library/Fonts/SFNSMono.ttf", "SF Mono"),
                    file("/System/Library/Fonts/Menlo.ttc", "Menlo"),
                ],
            }
        }
        "windows" => {
            let dir = env
                .var("WINDIR")
                .or_else(|| env.var("SystemRoot"))
                .unwrap_or_else(|| r"C:\Windows".to_owned());
            let font = |f: &str, name| Source::File(Path::new(&dir).join("Fonts").join(f), name);
            Candidates {
                regular: vec![font("segoeui.ttf", "Segoe UI")],
                semibold: vec![font("seguisb.ttf", "Segoe UI")],
                mono: vec![
                    font("consola.ttf", "Consolas"),
                    font("CascadiaMono.ttf", "Cascadia Mono"),
                ],
            }
        }
        _ => Candidates {
            regular: [
                "system-ui:weight=regular",
                "sans-serif:weight=regular",
                "Cantarell:weight=regular",
                "Noto Sans:weight=regular",
                "DejaVu Sans:weight=regular",
            ]
            .map(Source::Fontconfig)
            .to_vec(),
            semibold: [
                "system-ui:weight=semibold",
                "sans-serif:weight=semibold",
                "Cantarell:weight=semibold",
                "Noto Sans:weight=semibold",
                "DejaVu Sans:weight=bold",
            ]
            .map(Source::Fontconfig)
            .to_vec(),
            mono: [
                "monospace:weight=regular",
                "Noto Sans Mono:weight=regular",
                "DejaVu Sans Mono:weight=regular",
            ]
            .map(Source::Fontconfig)
            .to_vec(),
        },
    }
}

/// Find and prepare the system faces.  A role with no usable candidate is
/// `None` (the bundled face stands in); both sans weights must come from
/// one family.
pub fn load(env: &dyn Env) -> SystemFonts {
    let c = candidates(env);
    let mut sans = None;
    for (r, b) in c.regular.iter().zip(&c.semibold) {
        let regular = prepare(env, r, REGULAR, "system-sans-regular");
        let semibold = prepare(env, b, SEMIBOLD, "system-sans-semibold");
        if let (Some(r), Some(b)) = (regular, semibold) {
            sans = Some((r, b));
            break;
        }
    }
    let mono = c
        .mono
        .iter()
        .find_map(|m| prepare(env, m, REGULAR, "system-mono"));
    SystemFonts { sans, mono }
}

fn prepare(env: &dyn Env, source: &Source, weight: f32, key: &'static str) -> Option<Face> {
    let (path, index, name) = match source {
        Source::File(p, name) => (p.clone(), None, (*name).to_owned()),
        Source::Fontconfig(pattern) => {
            let (p, i) = env.fc_match(pattern)?;
            let name = p
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            (p, Some(i), name)
        }
    };
    let data = env.read(&path)?;
    let index = index.unwrap_or_else(|| collection_index(&data, weight));
    let face = ttf::Face::parse(&data, index).ok()?;
    // A fallback that is not the weight asked for (fontconfig's nearest
    // match, a collection without it) is still better than nothing, but a
    // regular standing in for a semibold is not a semibold.
    let coords = coordinates(&face, weight);
    let static_weight = f32::from(face.weight().to_number());
    if coords.is_empty() && (static_weight - weight).abs() > 150.0 {
        return None;
    }
    let file = path
        .file_name()
        .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
    let source = format!("{name} ({file})");
    if coords.is_empty() && instance::digits_are_tabular(&data, index) {
        let line_em = instance::line_em(&data, index)?;
        return Some(Face {
            key,
            source,
            bytes: Arc::new(data),
            index,
            line_em,
        });
    }
    // A rebuilt face is cached by the file's path, size and mtime: an OS
    // update that replaces the font invalidates it.
    let ck = env
        .stamp(&path)
        .map(|st| cache_key(&path, st, index, &coords));
    if let Some(bytes) = ck.as_deref().and_then(|k| env.cache_get(k))
        && let Some(line_em) = instance::line_em(&bytes, 0)
    {
        return Some(Face {
            key,
            source,
            bytes: Arc::new(bytes),
            index: 0,
            line_em,
        });
    }
    let built = instance::instance(&data, index, &coords)?;
    if let Some(k) = &ck {
        env.cache_put(k, &built.bytes);
    }
    Some(Face {
        key,
        source,
        bytes: Arc::new(built.bytes),
        index: 0,
        line_em: built.line_em,
    })
}

/// The face of a collection nearest `weight`, upright.
fn collection_index(data: &[u8], weight: f32) -> u32 {
    let n = ttf::fonts_in_collection(data).unwrap_or(1);
    (0..n)
        .filter_map(|i| ttf::Face::parse(data, i).ok().map(|f| (i, f)))
        .filter(|(_, f)| !f.is_italic() && !f.is_oblique())
        .min_by_key(|(_, f)| (f32::from(f.weight().to_number()) - weight).abs() as u32)
        .map_or(0, |(i, _)| i)
}

/// Variation coordinates for a variable face: the named instance nearest
/// `weight` at the default width (its other axes as the designer set
/// them, e.g. SF Mono's YAXS), at the text optical size.
pub fn coordinates(face: &ttf::Face<'_>, weight: f32) -> Vec<([u8; 4], f32)> {
    let axes: Vec<ttf::VariationAxis> = face.variation_axes().into_iter().collect();
    if axes.iter().all(|a| &a.tag.to_bytes() != b"wght") {
        return Vec::new();
    }
    let wght = axes.iter().position(|a| &a.tag.to_bytes() == b"wght");
    let wdth = axes.iter().position(|a| &a.tag.to_bytes() == b"wdth");
    let named = named_instances(face, axes.len());
    let pick = named
        .iter()
        .filter(|c| wdth.is_none_or(|w| (c[w] - axes[w].def_value).abs() < 0.5))
        .min_by(|a, b| {
            let d = |c: &Vec<f32>| wght.map_or(0.0, |w| (c[w] - weight).abs());
            d(a).total_cmp(&d(b))
        });
    let mut coords: Vec<([u8; 4], f32)> = match pick {
        Some(c) => axes
            .iter()
            .zip(c)
            .map(|(a, v)| (a.tag.to_bytes(), *v))
            .collect(),
        None => axes
            .iter()
            .map(|a| {
                let v = if &a.tag.to_bytes() == b"wght" {
                    weight.clamp(a.min_value, a.max_value)
                } else {
                    a.def_value
                };
                (a.tag.to_bytes(), v)
            })
            .collect(),
    };
    for (axis, (tag, v)) in axes.iter().zip(coords.iter_mut()) {
        if tag == b"opsz" {
            *v = TEXT_OPTICAL_SIZE.clamp(axis.min_value, axis.max_value);
        }
    }
    coords
}

/// The coordinates of every named instance in `fvar` (ttf-parser reads the
/// axes but not the instances).
fn named_instances(face: &ttf::Face<'_>, axis_count: usize) -> Vec<Vec<f32>> {
    let Some(fvar) = face.raw_face().table(ttf::Tag::from_bytes(b"fvar")) else {
        return Vec::new();
    };
    let u16_at = |at: usize| {
        fvar.get(at..at + 2)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let (Some(axes_at), Some(axis_size), Some(count), Some(size)) =
        (u16_at(4), u16_at(10), u16_at(12), u16_at(14))
    else {
        return Vec::new();
    };
    let start = axes_at + axis_count * axis_size;
    (0..count)
        .filter_map(|i| {
            let at = start + i * size + 4;
            (0..axis_count)
                .map(|a| {
                    fvar.get(at + 4 * a..at + 4 * a + 4)
                        .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32 / 65536.0)
                })
                .collect::<Option<Vec<f32>>>()
        })
        .collect()
}
