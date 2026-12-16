//! Local-first companion server for the OpenFLUME web build
//! (`openflume serve`; replaces `scripts/serve.ts`).
//!
//! What it does:
//!
//! * Serves a static directory (the wasm web build, `dist/`), with the SPA
//!   fallback to `index.html` for extension-less routes. The **real** path of
//!   every served file must stay inside the real static root, so a symlink
//!   planted in the directory cannot leak files from elsewhere on disk.
//! * `GET /api/library` → `{ components: [{ path, source, modifiedAt }],
//!   warnings? }` for a local directory of `*.component.rhai` files. Scans are
//!   bounded — per-file size, file count and aggregate bytes are capped — and
//!   skipped files are reported in the optional `warnings` array (absent when
//!   nothing was skipped).
//! * `POST /api/library/components` (`Content-Type: application/json`, body
//!   `{ fileName, source }`) writes `<fileName>.component.rhai` directly under
//!   the library root. `fileName` must be a slug (lowercase letters, digits,
//!   single hyphens: no slashes or dots), the body is capped at 256 KiB with a
//!   read timeout, and files are created exclusively: an existing file is
//!   never overwritten (409). Component files are code (sandboxed Rhai, see
//!   `docs/usercode.md`), so this is still a local-trust interface.
//!
//! Hard rules:
//!
//! * Binds `127.0.0.1` by default: this is a LOCAL companion, not a network
//!   service. On a non-loopback bind (anything other than 127.0.0.0/8, `::1`
//!   or `localhost`, e.g. `0.0.0.0`) the creation endpoint is DISABLED with
//!   403 unless remote writes are allowed explicitly; discovery and static
//!   serving stay read-only.
//! * Only GET/HEAD for static files, GET for discovery, POST on the creation
//!   endpoint; everything else gets 405 with an `Allow` header.
//! * Path traversal is blocked for static files, library symlinks and
//!   component creation (slug-only file names, containment re-checked).
//! * On a loopback bind, a request whose `Host` header does not name a
//!   loopback host is refused with 403 (DNS rebinding; see
//!   [`host_header_allowed`]).
//!
//! # Why not an HTTP crate
//!
//! The server is ~600 lines over `std::net`, with `httparse` for the request
//! head. The reason is the slow-client bounds the old Node server had: a
//! header deadline, a whole-request deadline and a body-read deadline that
//! answers 408. `tiny_http` exposes the body as a blocking reader with no
//! timeout, so a stalled upload would pin its worker thread until the peer
//! goes away. Here every connection is one thread with socket timeouts, one
//! request, then `Connection: close`.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};

pub const DEFAULT_PORT: u16 = 4174;
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const COMPONENT_SUFFIX: &str = ".component.rhai";

/// Per-file source size cap applied during discovery (256 KiB).
pub const MAX_COMPONENT_FILE_BYTES: u64 = 256 * 1024;
/// Maximum number of component files one scan returns.
pub const MAX_LIBRARY_COMPONENTS: usize = 256;
/// Maximum aggregate source bytes one scan returns (4 MiB).
pub const MAX_LIBRARY_TOTAL_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound on the JSON body accepted by the creation endpoint (256 KiB).
pub const MAX_COMPONENT_BODY_BYTES: usize = 256 * 1024;
/// Upper bound on `fileName`, so the final basename stays sane.
pub const MAX_COMPONENT_FILE_NAME_LENGTH: usize = 64;
/// Time budget for reading one POST body (slowloris bound).
pub const REQUEST_BODY_TIMEOUT: Duration = Duration::from_secs(15);
/// Headers must arrive within this long.
pub const HEADERS_TIMEOUT: Duration = Duration::from_secs(15);
/// A whole request must arrive within this long.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Largest request head (request line + headers) accepted.
const MAX_HEAD_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
/// Connections handled at once; further ones get 503.
const MAX_CONNECTIONS: usize = 64;

// ---------------------------------------------------------------------------
// Loopback check
// ---------------------------------------------------------------------------

/// True when `host` names a loopback interface: any 127.0.0.0/8 address,
/// `::1` (optionally bracketed, or the IPv4-mapped form `::ffff:127.x.y.z`),
/// or `localhost`. Everything else — including the wildcards `0.0.0.0` and
/// `::` and other hostnames — is non-loopback. Unrecognised spellings fail
/// CLOSED (writes disabled), never open.
#[must_use]
pub fn is_loopback_host(host: &str) -> bool {
    let mut h = host.trim().to_lowercase();
    if h.starts_with('[') && h.ends_with(']') {
        h = h[1..h.len() - 1].to_string();
    }
    if h == "localhost" || h == "localhost." || h == "::1" || h == "0:0:0:0:0:0:0:1" {
        return true;
    }
    if let Some(rest) = h.strip_prefix("::ffff:") {
        h = rest.to_string();
    }
    let octets: Vec<&str> = h.split('.').collect();
    if octets.len() != 4 {
        return false;
    }
    let parsed: Option<Vec<u32>> = octets
        .iter()
        .map(|o| {
            (!o.is_empty() && o.len() <= 3 && o.bytes().all(|b| b.is_ascii_digit()))
                .then(|| o.parse().ok())
                .flatten()
        })
        .collect();
    matches!(parsed, Some(p) if p[0] == 127 && p.iter().all(|&o| o <= 255))
}

/// The host name of a `Host` header value: the port and IPv6 brackets
/// removed (`localhost:4174` → `localhost`, `[::1]:4174` → `::1`).
fn host_header_name(value: &str) -> &str {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    match value.rsplit_once(':') {
        // One colon: `name:port`. More than one is a bare IPv6 literal.
        Some((name, port)) if !name.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) => {
            name
        }
        _ => value,
    }
}

/// DNS-rebinding guard: whether a request carrying this `Host` header may be
/// served by a server bound to `bind_host`.
///
/// A page on `http://attacker.example` whose name is re-pointed at 127.0.0.1
/// can make the browser send it requests to a loopback server; the only trace
/// is that `Host` still names the attacker. So on a loopback bind the header
/// must name a loopback host (`localhost`, 127.0.0.0/8, `[::1]`), and a
/// request without one is refused. A non-loopback bind is reachable from the
/// network anyway, under names the server cannot know, so it accepts any
/// `Host` (component creation there is already off unless explicitly
/// allowed).
#[must_use]
pub fn host_header_allowed(bind_host: &str, header: Option<&str>) -> bool {
    if !is_loopback_host(bind_host) {
        return true;
    }
    header.is_some_and(|h| is_loopback_host(host_header_name(h)))
}

// ---------------------------------------------------------------------------
// Default directories
// ---------------------------------------------------------------------------

/// The nearest ancestor of `cwd` that is an OpenFLUME checkout.
fn find_repo_root(cwd: &Path) -> Option<&Path> {
    cwd.ancestors()
        .find(|dir| dir.join("crates/app/Cargo.toml").is_file())
}

/// `openflume serve`'s static root when `--dir` is not given: `./dist` if it
/// holds a build (run from `crates/app`, or next to an unpacked web build),
/// else the trunk output `crates/app/dist` of the checkout containing `cwd`,
/// else `./dist`. The old Node server resolved its defaults against the
/// repository root the same way.
#[must_use]
pub fn default_dist_dir(cwd: &Path) -> PathBuf {
    let local = cwd.join("dist");
    if local.join("index.html").is_file() {
        return local;
    }
    match find_repo_root(cwd) {
        Some(root) => root.join("crates/app/dist"),
        None => local,
    }
}

/// `openflume serve`'s component library when `--library` is not given:
/// `library/components` of the checkout containing `cwd`, else
/// `./library/components`.
#[must_use]
pub fn default_library_dir(cwd: &Path) -> PathBuf {
    find_repo_root(cwd)
        .unwrap_or(cwd)
        .join("library/components")
}

// ---------------------------------------------------------------------------
// Component library discovery
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryComponent {
    /// POSIX-style path relative to the library root.
    pub path: String,
    /// Full UTF-8 source of the component file.
    pub source: String,
    /// File mtime, ISO-8601 (UTC, millisecond precision).
    pub modified_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryScan {
    pub components: Vec<LibraryComponent>,
    /// Notes about skipped files; empty when nothing was skipped.
    pub warnings: Vec<String>,
}

/// Scan bounds; any field may be overridden (mainly for tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    pub max_file_bytes: u64,
    pub max_files: usize,
    pub max_total_bytes: u64,
}

impl Default for ScanLimits {
    fn default() -> Self {
        ScanLimits {
            max_file_bytes: MAX_COMPONENT_FILE_BYTES,
            max_files: MAX_LIBRARY_COMPONENTS,
            max_total_bytes: MAX_LIBRARY_TOTAL_BYTES,
        }
    }
}

struct Candidate {
    rel: String,
    real_path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// UTF-16 code-unit order: the order of `scanLibrary`'s `<` on JS strings.
fn js_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn to_posix(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC) for a timestamp.
#[must_use]
pub fn iso_timestamp(time: SystemTime) -> String {
    let millis = match time.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    };
    let secs = millis.div_euclid(1000);
    let ms = millis.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{ms:03}Z",
        tod / 3600,
        tod % 3600 / 60,
        tod % 60
    )
}

fn walk(
    dir: &Path,
    root: &Path,
    visited: &mut HashSet<PathBuf>,
    candidates: &mut Vec<Candidate>,
    seen: &mut usize,
    max_files: usize,
) {
    let Ok(real_dir) = dir.canonicalize() else {
        return; // dangling symlink or unreadable directory
    };
    if !real_dir.starts_with(root) {
        return; // symlink escape: block
    }
    if !visited.insert(real_dir) {
        return; // symlink cycle: block
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let full = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            walk(&full, root, visited, candidates, seen, max_files);
            continue;
        }
        if !(file_type.is_file() || file_type.is_symlink()) {
            continue;
        }
        if !entry
            .file_name()
            .to_string_lossy()
            .ends_with(COMPONENT_SUFFIX)
        {
            continue;
        }
        // Containment check on the real target blocks symlink escapes.
        let Ok(real_file) = full.canonicalize() else {
            continue;
        };
        if !real_file.starts_with(root) {
            continue;
        }
        let Ok(meta) = fs::metadata(&real_file) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(rel) = full.strip_prefix(root) else {
            continue;
        };
        let candidate = Candidate {
            rel: to_posix(rel),
            real_path: real_file,
            size: meta.len(),
            modified: meta.modified().ok(),
        };
        *seen += 1;
        if max_files == 0 {
            continue;
        }
        // Keep only the lexicographically first `max_files`: deterministic
        // ordering without retaining an unbounded tree.
        let at = candidates.partition_point(|c| js_cmp(&c.rel, &candidate.rel).is_lt());
        candidates.insert(at, candidate);
        if candidates.len() > max_files {
            candidates.pop();
        }
    }
}

/// Recursively collect every `*.component.rhai` file under `library_dir`,
/// bounded by `limits`.
///
/// * Deterministic: candidates are ordered by relative POSIX path (UTF-16
///   code-unit order) BEFORE the limits apply, so the same library always
///   yields the same listing, skips and warnings.
/// * Symlink escapes are blocked: every returned file's real path must live
///   inside the real library root, the file is read THROUGH that path, and
///   directory symlinks are cycle-guarded.
/// * Bounded: files over `max_file_bytes` are skipped, at most `max_files`
///   are listed, and at most `max_total_bytes` of source (by stat size) is
///   returned. Every skip is reported in `warnings`.
/// * Best effort: files that vanish or become unreadable mid-scan are
///   skipped; a missing library root yields an empty result.
pub fn scan_library(library_dir: &Path, limits: ScanLimits) -> io::Result<LibraryScan> {
    let root = match library_dir.canonicalize() {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(LibraryScan::default()),
        Err(e) => return Err(e),
    };
    let mut candidates = Vec::new();
    let mut seen = 0usize;
    walk(
        &root,
        &root,
        &mut HashSet::new(),
        &mut candidates,
        &mut seen,
        limits.max_files,
    );

    let mut warnings = Vec::new();
    let mut components = Vec::new();
    if seen > limits.max_files {
        warnings.push(format!(
            "Component count limit: only the first {} of {seen} component files (sorted by path) are listed.",
            limits.max_files
        ));
    }
    let mut total: u64 = 0;
    let count = candidates.len();
    for (i, c) in candidates.into_iter().enumerate() {
        if c.size > limits.max_file_bytes {
            warnings.push(format!(
                "\"{}\" is {} bytes, over the {}-byte per-file limit — skipped.",
                c.rel, c.size, limits.max_file_bytes
            ));
            continue;
        }
        if total + c.size > limits.max_total_bytes {
            warnings.push(format!(
                "Aggregate size limit: the {}-byte cap was reached, so this and {} later component file(s) are omitted.",
                limits.max_total_bytes,
                count - i - 1
            ));
            break;
        }
        let Ok(source) = fs::read_to_string(&c.real_path) else {
            continue; // vanished, unreadable or not UTF-8: skip
        };
        total += c.size;
        components.push(LibraryComponent {
            path: c.rel,
            source,
            modified_at: iso_timestamp(c.modified.unwrap_or(UNIX_EPOCH)),
        });
    }
    Ok(LibraryScan {
        components,
        warnings,
    })
}

// ---------------------------------------------------------------------------
// Component library creation (constrained local write)
// ---------------------------------------------------------------------------

/// Slug-like basenames only: lowercase letters/digits in one or more segments
/// joined by single hyphens (`pump`, `pump-2stage`). No separators, no dots,
/// no leading/trailing hyphens, so `<fileName>.component.rhai` can never
/// escape the library root.
#[must_use]
pub fn is_valid_component_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_COMPONENT_FILE_NAME_LENGTH
        && name.split('-').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    #[error("Invalid component file name \"{0}\".")]
    InvalidName(String),
    /// The target already exists (exclusive create).
    #[error("Component \"{0}{COMPONENT_SUFFIX}\" already exists.")]
    Conflict(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Create a new component file directly under `library_dir` and return its
/// discovery record.
///
/// The library directory is created when missing. The file is created
/// exclusively (`O_CREAT|O_EXCL`): if anything already exists at the target —
/// file or symlink — [`CreateError::Conflict`] is returned and nothing is
/// overwritten.
pub fn create_library_component(
    library_dir: &Path,
    file_name: &str,
    source: &str,
) -> Result<LibraryComponent, CreateError> {
    if !is_valid_component_file_name(file_name) {
        return Err(CreateError::InvalidName(file_name.to_string()));
    }
    fs::create_dir_all(library_dir)?;
    let target = library_dir.join(format!("{file_name}{COMPONENT_SUFFIX}"));
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(CreateError::Conflict(file_name.to_string()));
        }
        Err(e) => return Err(e.into()),
    };
    file.write_all(source.as_bytes())?;
    drop(file);
    let modified = fs::metadata(&target)?.modified().unwrap_or(UNIX_EPOCH);
    Ok(LibraryComponent {
        path: format!("{file_name}{COMPONENT_SUFFIX}"),
        source: source.to_string(),
        modified_at: iso_timestamp(modified),
    })
}

// ---------------------------------------------------------------------------
// Static file helpers
// ---------------------------------------------------------------------------

#[must_use]
pub fn mime_type_for(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    match ext.as_str() {
        ".html" => "text/html; charset=utf-8",
        ".js" | ".mjs" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".json" | ".map" => "application/json; charset=utf-8",
        ".webmanifest" => "application/manifest+json",
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".ico" => "image/x-icon",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",
        ".ttf" => "font/ttf",
        ".wasm" => "application/wasm",
        ".txt" => "text/plain; charset=utf-8",
        ".xml" => "application/xml",
        ".pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Map a URL path to a file inside `root`, or `None` when the resolution is
/// unsafe (undecodable escapes, NUL bytes, or a result outside the root). Dot
/// segments — including percent-encoded ones — are normalised away lexically,
/// so `/../x` can never escape; the containment check is belt and braces.
#[must_use]
pub fn resolve_static_path(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(url_path)?;
    if decoded.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in decoded.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            // A drive or stream separator would let `join` leave the root.
            s if cfg!(windows) && s.contains(':') => return None,
            s => parts.push(s),
        }
    }
    let root = std::path::absolute(root).ok()?;
    let mut resolved = root.clone();
    resolved.extend(&parts);
    let escapes = resolved
        .strip_prefix(&root)
        .map(|rel| rel.components().any(|c| !matches!(c, Component::Normal(_))))
        .unwrap_or(true);
    (!escapes).then_some(resolved)
}

// ---------------------------------------------------------------------------
// Configuration and lifecycle
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    /// 0 picks an ephemeral port (tests).
    pub port: u16,
    pub dist_dir: PathBuf,
    pub library_dir: PathBuf,
    /// Re-enables the component-creation endpoint on a non-loopback bind.
    /// Ignored on loopback binds, where creation is always enabled.
    pub allow_remote_writes: bool,
    /// Body-read timeout for POST (tests shrink it).
    pub body_timeout: Duration,
}

impl ServerConfig {
    pub fn new(dist_dir: impl Into<PathBuf>, library_dir: impl Into<PathBuf>) -> Self {
        ServerConfig {
            host: DEFAULT_HOST.to_string(),
            port: DEFAULT_PORT,
            dist_dir: dist_dir.into(),
            library_dir: library_dir.into(),
            allow_remote_writes: false,
            body_timeout: REQUEST_BODY_TIMEOUT,
        }
    }

    /// Whether `POST /api/library/components` is enabled.
    #[must_use]
    pub fn writes_enabled(&self) -> bool {
        is_loopback_host(&self.host) || self.allow_remote_writes
    }
}

struct Shared {
    config: ServerConfig,
    writes_enabled: bool,
    shutdown: AtomicBool,
    active: AtomicUsize,
}

/// A bound, not yet running server.
pub struct Server {
    listener: TcpListener,
    shared: Arc<Shared>,
}

/// Stops a running [`Server`].
#[derive(Clone)]
pub struct ServerHandle {
    shared: Arc<Shared>,
    addr: SocketAddr,
}

impl ServerHandle {
    /// Ask the server to stop accepting and return from [`Server::run`].
    pub fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        // Wake the blocking accept.
        let wake: SocketAddr = if self.addr.ip().is_unspecified() {
            let ip = if self.addr.is_ipv4() {
                std::net::Ipv4Addr::LOCALHOST.into()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            };
            SocketAddr::new(ip, self.addr.port())
        } else {
            self.addr
        };
        let _ = TcpStream::connect_timeout(&wake, Duration::from_secs(1));
    }
}

impl Server {
    pub fn bind(config: ServerConfig) -> io::Result<Server> {
        let host = config
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let addr = (host.as_str(), config.port)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "cannot resolve host"))?;
        Server::with_listener(config, TcpListener::bind(addr)?)
    }

    /// Serve on an already-bound listener. The write gate still keys off
    /// `config.host`, so tests can exercise a non-loopback configuration
    /// without listening on a non-loopback interface.
    pub fn with_listener(config: ServerConfig, listener: TcpListener) -> io::Result<Server> {
        let writes_enabled = config.writes_enabled();
        Ok(Server {
            listener,
            shared: Arc::new(Shared {
                config,
                writes_enabled,
                shutdown: AtomicBool::new(false),
                active: AtomicUsize::new(0),
            }),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    #[must_use]
    pub fn config(&self) -> &ServerConfig {
        &self.shared.config
    }

    pub fn handle(&self) -> io::Result<ServerHandle> {
        Ok(ServerHandle {
            shared: self.shared.clone(),
            addr: self.local_addr()?,
        })
    }

    /// Serve until [`ServerHandle::shutdown`]. One thread per connection,
    /// at most `MAX_CONNECTIONS` at once.
    pub fn run(self) -> io::Result<()> {
        for stream in self.listener.incoming() {
            if self.shared.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else {
                continue;
            };
            if self.shared.active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                self.shared.active.fetch_sub(1, Ordering::SeqCst);
                let mut stream = stream;
                let _ = write_text(&mut stream, 503, "Service Unavailable\n", None, false);
                continue;
            }
            let shared = self.shared.clone();
            let spawned = std::thread::Builder::new()
                .name("openflume-serve".into())
                .spawn(move || {
                    let _guard = ConnectionGuard(shared.clone());
                    handle_connection(stream, &shared);
                });
            if spawned.is_err() {
                self.shared.active.fetch_sub(1, Ordering::SeqCst);
            }
        }
        Ok(())
    }
}

struct ConnectionGuard(Arc<Shared>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

fn write_head(stream: &mut TcpStream, status: u16, headers: &[(&str, String)]) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    stream.write_all(head.as_bytes())
}

fn write_json(stream: &mut TcpStream, status: u16, body: &Value) -> io::Result<()> {
    let payload = body.to_string();
    write_head(
        stream,
        status,
        &[
            ("Content-Type", "application/json; charset=utf-8".into()),
            ("Content-Length", payload.len().to_string()),
            ("Cache-Control", "no-store".into()),
            ("X-Content-Type-Options", "nosniff".into()),
        ],
    )?;
    stream.write_all(payload.as_bytes())
}

fn write_text(
    stream: &mut TcpStream,
    status: u16,
    message: &str,
    allow: Option<&str>,
    head_only: bool,
) -> io::Result<()> {
    let mut headers = vec![
        ("Content-Type", "text/plain; charset=utf-8".to_string()),
        ("Content-Length", message.len().to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
    ];
    if let Some(a) = allow {
        headers.push(("Allow", a.to_string()));
    }
    write_head(stream, status, &headers)?;
    if !head_only {
        stream.write_all(message.as_bytes())?;
    }
    Ok(())
}

struct RequestHead {
    method: String,
    target: String,
    host: Option<String>,
    content_length: Option<usize>,
    content_type: Option<String>,
    expect_continue: bool,
    chunked: bool,
}

enum HeadError {
    /// Answer with this status and close.
    Reply(u16, &'static str),
    /// Peer went away or timed out: close silently.
    Drop,
}

fn timed_out(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// Read until the request head is complete. Returns the head and any body
/// bytes that arrived with it.
fn read_head(
    stream: &mut TcpStream,
    started: Instant,
) -> Result<(RequestHead, Vec<u8>), HeadError> {
    let mut buf: Vec<u8> = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    loop {
        let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(len)) => {
                let head = interpret_head(&req)?;
                return Ok((head, buf[len..].to_vec()));
            }
            Ok(httparse::Status::Partial) => {}
            Err(httparse::Error::TooManyHeaders) => {
                return Err(HeadError::Reply(431, "Too many headers.\n"));
            }
            Err(_) => return Err(HeadError::Reply(400, "Bad Request\n")),
        }
        if buf.len() >= MAX_HEAD_BYTES {
            return Err(HeadError::Reply(431, "Request head too large.\n"));
        }
        let elapsed = started.elapsed();
        if elapsed >= HEADERS_TIMEOUT {
            return Err(HeadError::Drop);
        }
        let _ = stream.set_read_timeout(Some(HEADERS_TIMEOUT - elapsed));
        match stream.read(&mut chunk) {
            Ok(0) => return Err(HeadError::Drop),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(HeadError::Drop),
        }
    }
}

fn interpret_head(req: &httparse::Request<'_, '_>) -> Result<RequestHead, HeadError> {
    let (Some(method), Some(target)) = (req.method, req.path) else {
        return Err(HeadError::Reply(400, "Bad Request\n"));
    };
    let mut content_length: Option<usize> = None;
    let mut content_type = None;
    let mut host = None;
    let mut expect_continue = false;
    let mut chunked = false;
    for h in req.headers.iter() {
        let name = h.name.to_ascii_lowercase();
        let value = String::from_utf8_lossy(h.value).trim().to_string();
        match name.as_str() {
            "content-length" => {
                let n: usize = value
                    .parse()
                    .map_err(|_| HeadError::Reply(400, "Invalid Content-Length.\n"))?;
                if content_length.is_some_and(|prev| prev != n) {
                    return Err(HeadError::Reply(400, "Conflicting Content-Length.\n"));
                }
                content_length = Some(n);
            }
            "content-type" => content_type = Some(value),
            "host" => {
                if host.is_some() {
                    return Err(HeadError::Reply(400, "Duplicate Host header.\n"));
                }
                host = Some(value);
            }
            "expect" => expect_continue = value.eq_ignore_ascii_case("100-continue"),
            "transfer-encoding" => chunked = true,
            _ => {}
        }
    }
    Ok(RequestHead {
        method: method.to_string(),
        target: target.to_string(),
        host,
        content_length,
        content_type,
        expect_continue,
        chunked,
    })
}

/// After answering without having read the whole request, let the peer finish
/// sending so a TCP reset does not destroy the response in flight.
fn drain_and_close(stream: &mut TcpStream) {
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut sink = [0u8; 8192];
    let mut drained = 0usize;
    while drained < 2 * 1024 * 1024 {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
}

fn handle_connection(mut stream: TcpStream, shared: &Shared) {
    let started = Instant::now();
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
    let (head, early_body) = match read_head(&mut stream, started) {
        Ok(v) => v,
        Err(HeadError::Reply(status, message)) => {
            let _ = write_text(&mut stream, status, message, None, false);
            drain_and_close(&mut stream);
            return;
        }
        Err(HeadError::Drop) => return,
    };
    let result = route(&mut stream, shared, &head, early_body, started);
    if let Err(e) = result {
        eprintln!("[serve] unexpected request error: {e}");
    }
    drain_and_close(&mut stream);
}

fn route(
    stream: &mut TcpStream,
    shared: &Shared,
    head: &RequestHead,
    early_body: Vec<u8>,
    started: Instant,
) -> io::Result<()> {
    let target = head.target.as_str();
    if !target.starts_with('/') {
        return write_text(stream, 400, "Bad Request\n", None, false);
    }
    if !host_header_allowed(&shared.config.host, head.host.as_deref()) {
        return write_text(
            stream,
            403,
            "Forbidden: this server only answers requests addressed to localhost \
             (Host header check against DNS rebinding).\n",
            None,
            false,
        );
    }
    let pathname = target.split(['?', '#']).next().unwrap_or("/");
    let method = head.method.as_str();

    if pathname == "/api/library" {
        if method != "GET" {
            return write_text(stream, 405, "Method Not Allowed\n", Some("GET"), false);
        }
        return match scan_library(&shared.config.library_dir, ScanLimits::default()) {
            Ok(scan) => {
                let mut body = json!({ "components": scan.components });
                if !scan.warnings.is_empty() {
                    body["warnings"] = json!(scan.warnings);
                }
                write_json(stream, 200, &body)
            }
            Err(e) => {
                // Filesystem details stay in the server log.
                eprintln!("[serve] library scan failed: {e}");
                write_json(
                    stream,
                    500,
                    &json!({ "error": "Failed to scan the component library." }),
                )
            }
        };
    }

    if pathname == "/api/library/components" {
        if method != "POST" {
            return write_text(stream, 405, "Method Not Allowed\n", Some("POST"), false);
        }
        if !shared.writes_enabled {
            return write_json(
                stream,
                403,
                &json!({ "error":
                    "Component creation is disabled because the server is bound to a \
                     non-loopback interface. Restart with --allow-remote-writes (or \
                     ALLOW_REMOTE_WRITES=1) to enable it (see library/README.md for the \
                     trust implications)." }),
            );
        }
        return handle_create_component(stream, shared, head, early_body, started);
    }

    if method != "GET" && method != "HEAD" {
        return write_text(
            stream,
            405,
            "Method Not Allowed\n",
            Some("GET, HEAD"),
            false,
        );
    }
    serve_static(stream, shared, pathname, method == "HEAD")
}

fn handle_create_component(
    stream: &mut TcpStream,
    shared: &Shared,
    head: &RequestHead,
    early_body: Vec<u8>,
    started: Instant,
) -> io::Result<()> {
    let media_type = head
        .content_type
        .as_deref()
        .map(|c| c.split(';').next().unwrap_or("").trim().to_lowercase());
    if media_type.as_deref() != Some("application/json") {
        return write_json(
            stream,
            415,
            &json!({ "error": "Content-Type must be application/json." }),
        );
    }
    if head.chunked {
        return write_json(
            stream,
            411,
            &json!({ "error": "Content-Length is required (chunked bodies are not supported)." }),
        );
    }
    let declared = head.content_length.unwrap_or(0);
    let too_large = || json!({ "error": format!("Request body exceeds the {MAX_COMPONENT_BODY_BYTES}-byte limit.") });
    if declared > MAX_COMPONENT_BODY_BYTES {
        return write_json(stream, 413, &too_large());
    }
    if head.expect_continue && early_body.is_empty() && declared > 0 {
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }

    // Read exactly `declared` bytes within the body budget.
    let timeout = shared.config.body_timeout;
    let body_started = Instant::now();
    let mut body = early_body;
    body.truncate(declared);
    let mut chunk = [0u8; 8192];
    while body.len() < declared {
        let elapsed = body_started.elapsed();
        let whole_elapsed = started.elapsed();
        if elapsed >= timeout || whole_elapsed >= REQUEST_TIMEOUT {
            return write_json(
                stream,
                408,
                &json!({ "error": format!("Request body timed out after {} ms.", timeout.as_millis()) }),
            );
        }
        let remaining = (timeout - elapsed).min(REQUEST_TIMEOUT - whole_elapsed);
        let _ = stream.set_read_timeout(Some(remaining.max(Duration::from_millis(1))));
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(()), // the peer went away: nothing useful can be sent
            Ok(n) => {
                let take = n.min(declared - body.len());
                body.extend_from_slice(&chunk[..take]);
            }
            Err(e) if timed_out(&e) => {
                return write_json(
                    stream,
                    408,
                    &json!({ "error": format!("Request body timed out after {} ms.", timeout.as_millis()) }),
                );
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Ok(()),
        }
    }

    let text = String::from_utf8_lossy(&body);
    // Tolerate a UTF-8 BOM; everything else must be strict JSON.
    let parsed: Result<Value, _> = serde_json::from_str(text.trim_start_matches('\u{feff}'));
    let Ok(parsed) = parsed else {
        return write_json(
            stream,
            400,
            &json!({ "error": "Request body is not valid JSON." }),
        );
    };
    let Value::Object(fields) = parsed else {
        return write_json(
            stream,
            400,
            &json!({ "error": "Request body must be a JSON object with \"fileName\" and \"source\"." }),
        );
    };
    let file_name = fields
        .get("fileName")
        .and_then(Value::as_str)
        .filter(|n| is_valid_component_file_name(n));
    let Some(file_name) = file_name else {
        return write_json(
            stream,
            400,
            &json!({ "error":
                "fileName must be a slug-like basename: 1-64 characters of lowercase letters, \
                 digits, and single hyphens between segments (no slashes, dots, or \
                 leading/trailing hyphens)." }),
        );
    };
    let source = fields
        .get("source")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let Some(source) = source else {
        return write_json(
            stream,
            400,
            &json!({ "error": "source must be a non-empty string of component source." }),
        );
    };

    match create_library_component(&shared.config.library_dir, file_name, source) {
        Ok(component) => write_json(
            stream,
            201,
            &serde_json::to_value(component).expect("a component record serialises"),
        ),
        Err(e @ CreateError::Conflict(_)) => {
            write_json(stream, 409, &json!({ "error": e.to_string() }))
        }
        Err(e) => {
            // EACCES, ENOSPC, ...: log details server-side, answer generically.
            eprintln!("[serve] component creation failed: {e}");
            write_json(
                stream,
                500,
                &json!({ "error": "Failed to create the component." }),
            )
        }
    }
}

/// Stat `candidate` for serving, requiring its REAL path (all symlinks
/// resolved) to stay inside the real static root. Returns the real path so the
/// response streams the exact file that passed the check.
fn stat_contained_file(real_root: &Path, candidate: &Path) -> Option<(PathBuf, u64)> {
    let real = candidate.canonicalize().ok()?;
    if !real.starts_with(real_root) {
        return None; // symlink escape: refuse
    }
    let meta = fs::metadata(&real).ok()?;
    meta.is_file().then_some((real, meta.len()))
}

fn serve_static(
    stream: &mut TcpStream,
    shared: &Shared,
    pathname: &str,
    head_only: bool,
) -> io::Result<()> {
    let dist_root = &shared.config.dist_dir;
    let Some(resolved) = resolve_static_path(dist_root, pathname) else {
        return write_text(stream, 404, "Not Found\n", None, head_only);
    };
    // dist may not exist yet (serve before a build): not cached, so a later
    // build is picked up without a restart.
    let real_root = dist_root.canonicalize().ok();
    let contained = |p: &Path| real_root.as_deref().and_then(|r| stat_contained_file(r, p));

    // Every served path (direct file, directory index or SPA shell) must
    // realpath to inside the real static root.
    let mut found = contained(&resolved);
    if found.is_none() && resolved.is_dir() {
        found = contained(&resolved.join("index.html"));
    }
    if found.is_none() {
        // SPA fallback: extension-less routes serve the app shell.
        if Path::new(pathname).extension().is_none() {
            return match contained(&dist_root.join("index.html")) {
                Some((path, size)) => send_file(stream, &path, size, head_only),
                None => write_text(
                    stream,
                    503,
                    "index.html not found in the static directory: build the web app first.\n",
                    None,
                    head_only,
                ),
            };
        }
        return write_text(stream, 404, "Not Found\n", None, head_only);
    }
    let (path, size) = found.expect("checked above");
    send_file(stream, &path, size, head_only)
}

fn send_file(stream: &mut TcpStream, path: &Path, size: u64, head_only: bool) -> io::Result<()> {
    let file = if head_only {
        None
    } else {
        fs::File::open(path).ok()
    };
    if !head_only && file.is_none() {
        return write_text(stream, 404, "Not Found\n", None, false);
    }
    write_head(
        stream,
        200,
        &[
            (
                "Content-Type",
                mime_type_for(&path.to_string_lossy()).into(),
            ),
            ("Content-Length", size.to_string()),
            ("X-Content-Type-Options", "nosniff".into()),
        ],
    )?;
    if let Some(file) = file {
        // `take(size)`: a file that grows after the stat must not exceed the
        // declared length.
        io::copy(&mut file.take(size), stream)?;
    }
    Ok(())
}
