//! Port of `scripts/__tests__/serve.test.ts`: the scan / path / create helpers
//! are called directly; the HTTP layer, including the constrained
//! `POST /api/library/components` endpoint, runs on an ephemeral localhost
//! port against temp directories.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use openflume_cli::serve::{
    CreateError, MAX_COMPONENT_BODY_BYTES, MAX_COMPONENT_FILE_BYTES, ScanLimits, Server,
    ServerConfig, ServerHandle, create_library_component, default_dist_dir, default_library_dir,
    host_header_allowed, is_loopback_host, is_valid_component_file_name, mime_type_for,
    resolve_static_path, scan_library,
};
use serde_json::{Value, json};
use tempfile::TempDir;

fn write(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, content).unwrap();
}

/// `library/components` fixture: nested components plus files that must be
/// ignored, and a static build in `dist`.
fn fixture() -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    write(root, "library/components/zeta.component.rhai", "// zeta\n");
    write(
        root,
        "library/components/alpha.component.rhai",
        "// alpha\n",
    );
    write(
        root,
        "library/components/nested/beta.component.rhai",
        "// beta\n",
    );
    write(
        root,
        "library/components/notes.rhai",
        "// not a component\n",
    );
    write(
        root,
        "library/components/draft.component.ts",
        "// wrong suffix\n",
    );
    write(
        root,
        "library/components/legacy.component.js",
        "// legacy suffix\n",
    );
    write(root, "library/components/README.md", "# docs\n");
    write(
        root,
        "dist/index.html",
        "<!doctype html><title>app</title>\n",
    );
    write(root, "dist/assets/app.js", "console.log(\"app\");\n");
    write(root, "dist/assets/app.css", "body { margin: 0; }\n");
    let library = root.join("library/components");
    let dist = root.join("dist");
    (tmp, library, dist)
}

fn paths(scan: &openflume_cli::serve::LibraryScan) -> Vec<&str> {
    scan.components.iter().map(|c| c.path.as_str()).collect()
}

// ── scan_library ───────────────────────────────────────────────────────────

#[test]
fn scan_finds_only_component_files_sorted_deterministically() {
    let (_tmp, library, _) = fixture();
    let scan = scan_library(&library, ScanLimits::default()).unwrap();
    assert_eq!(
        paths(&scan),
        [
            "alpha.component.rhai",
            "nested/beta.component.rhai",
            "zeta.component.rhai"
        ]
    );
    assert!(scan.warnings.is_empty());
}

#[test]
fn scan_returns_source_and_iso_modified_at() {
    let (_tmp, library, _) = fixture();
    let scan = scan_library(&library, ScanLimits::default()).unwrap();
    let alpha = scan
        .components
        .iter()
        .find(|c| c.path == "alpha.component.rhai")
        .unwrap();
    assert!(alpha.source.contains("alpha"));
    let t = &alpha.modified_at;
    assert_eq!(t.len(), 24, "{t}");
    assert!(t.ends_with('Z') && t.as_bytes()[10] == b'T' && t.as_bytes()[19] == b'.');
    assert!(t.starts_with("20"), "{t}");
}

#[test]
fn scan_of_a_missing_directory_is_empty() {
    let (tmp, _, _) = fixture();
    let scan = scan_library(&tmp.path().join("no-such-dir"), ScanLimits::default()).unwrap();
    assert!(scan.components.is_empty() && scan.warnings.is_empty());
}

#[cfg(unix)]
#[test]
fn scan_blocks_symlink_escapes_outside_the_library_root() {
    let (tmp, library, _) = fixture();
    let outside = tmp.path().join("secret.component.rhai");
    fs::write(&outside, "// secret\n").unwrap();
    std::os::unix::fs::symlink(&outside, library.join("escape.component.rhai")).unwrap();
    // A directory symlink pointing out must not be followed either.
    let outside_dir = tmp.path().join("outside-dir");
    write(&outside_dir, "x.component.rhai", "// secret dir\n");
    std::os::unix::fs::symlink(&outside_dir, library.join("dirlink")).unwrap();
    let scan = scan_library(&library, ScanLimits::default()).unwrap();
    let listed = paths(&scan);
    assert!(!listed.contains(&"escape.component.rhai"), "{listed:?}");
    assert!(
        listed.iter().all(|p| !p.starts_with("dirlink")),
        "{listed:?}"
    );
    assert!(scan.components.iter().all(|c| !c.source.contains("secret")));
    assert!(listed.contains(&"alpha.component.rhai"));
}

#[cfg(unix)]
#[test]
fn scan_keeps_symlinks_that_stay_inside_the_root() {
    let (_tmp, library, _) = fixture();
    std::os::unix::fs::symlink(
        library.join("alpha.component.rhai"),
        library.join("inside.component.rhai"),
    )
    .unwrap();
    let scan = scan_library(&library, ScanLimits::default()).unwrap();
    assert!(paths(&scan).contains(&"inside.component.rhai"));
}

fn make_library(files: &[(&str, String)]) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("lib");
    for (rel, content) in files {
        write(&dir, rel, content);
    }
    (tmp, dir)
}

#[test]
fn scan_skips_files_over_the_per_file_limit_with_a_warning() {
    let (_t, dir) = make_library(&[
        ("ok.component.rhai", "// ok\n".into()),
        (
            "huge.component.rhai",
            format!("// {}", "x".repeat(MAX_COMPONENT_FILE_BYTES as usize)),
        ),
    ]);
    let scan = scan_library(&dir, ScanLimits::default()).unwrap();
    assert_eq!(paths(&scan), ["ok.component.rhai"]);
    assert_eq!(scan.warnings.len(), 1);
    assert!(scan.warnings[0].contains("huge.component.rhai"));
    assert!(scan.warnings[0].contains(&MAX_COMPONENT_FILE_BYTES.to_string()));
}

#[test]
fn scan_serves_a_file_exactly_at_the_per_file_limit() {
    let (_t, dir) = make_library(&[(
        "max.component.rhai",
        "x".repeat(MAX_COMPONENT_FILE_BYTES as usize),
    )]);
    let scan = scan_library(&dir, ScanLimits::default()).unwrap();
    assert_eq!(paths(&scan), ["max.component.rhai"]);
    assert!(scan.warnings.is_empty());
}

#[test]
fn scan_applies_the_count_limit_in_sorted_path_order() {
    let (_t, dir) = make_library(&[
        ("a.component.rhai", "// a\n".into()),
        ("b.component.rhai", "// b\n".into()),
        ("c.component.rhai", "// c\n".into()),
    ]);
    let limits = ScanLimits {
        max_files: 2,
        ..ScanLimits::default()
    };
    let first = scan_library(&dir, limits).unwrap();
    let second = scan_library(&dir, limits).unwrap();
    assert_eq!(paths(&first), ["a.component.rhai", "b.component.rhai"]);
    assert_eq!(first.warnings.len(), 1);
    assert!(
        first.warnings[0].contains("count limit") && first.warnings[0].contains("first 2 of 3"),
        "{}",
        first.warnings[0]
    );
    assert_eq!(first, second, "fully deterministic, warnings included");
}

#[test]
fn scan_applies_the_aggregate_byte_limit() {
    let (_t, dir) = make_library(&[
        ("a.component.rhai", "a".repeat(10)),
        ("b.component.rhai", "b".repeat(10)),
        ("c.component.rhai", "c".repeat(10)),
    ]);
    let scan = scan_library(
        &dir,
        ScanLimits {
            max_total_bytes: 25,
            ..ScanLimits::default()
        },
    )
    .unwrap();
    assert_eq!(paths(&scan), ["a.component.rhai", "b.component.rhai"]);
    assert_eq!(scan.warnings.len(), 1);
    assert!(scan.warnings[0].contains("Aggregate size limit"));
    assert!(scan.warnings[0].contains("25"));
}

// ── names, creation ────────────────────────────────────────────────────────

#[test]
fn accepts_slug_like_basenames() {
    for ok in ["a", "pump", "pump-2", "a1-b2", "0", &"x".repeat(64)] {
        assert!(is_valid_component_file_name(ok), "{ok}");
    }
}

#[test]
fn rejects_anything_that_is_not_a_simple_slug_basename() {
    for bad in [
        "",
        "..",
        "../evil",
        "a/b",
        "a\\b",
        "Foo",
        "foo bar",
        "foo_bar",
        "foo.component",
        "foo.component.rhai",
        "-foo",
        "foo-",
        "foo--bar",
        "é",
        &"x".repeat(65),
    ] {
        assert!(!is_valid_component_file_name(bad), "{bad:?}");
    }
}

#[test]
fn create_makes_the_directory_writes_the_file_and_returns_its_record() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("unit-create/components");
    let source = "// unit\n";
    let record = create_library_component(&dir, "unit-pump", source).unwrap();
    assert_eq!(record.path, "unit-pump.component.rhai");
    assert_eq!(record.source, source);
    assert!(record.modified_at.ends_with('Z'));
    assert_eq!(
        fs::read_to_string(dir.join("unit-pump.component.rhai")).unwrap(),
        source
    );
    // Exclusive: a second create conflicts and leaves the original alone.
    let err = create_library_component(&dir, "unit-pump", "changed").unwrap_err();
    assert!(matches!(err, CreateError::Conflict(_)), "{err}");
    assert_eq!(
        fs::read_to_string(dir.join("unit-pump.component.rhai")).unwrap(),
        source
    );
}

#[cfg(unix)]
#[test]
fn create_never_follows_an_existing_symlink() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("lib");
    fs::create_dir_all(&dir).unwrap();
    let target = tmp.path().join("victim.txt");
    fs::write(&target, "original").unwrap();
    std::os::unix::fs::symlink(&target, dir.join("link.component.rhai")).unwrap();
    let err = create_library_component(&dir, "link", "pwned").unwrap_err();
    assert!(matches!(err, CreateError::Conflict(_)), "{err}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "original");
}

#[test]
fn create_rejects_invalid_names_before_touching_the_filesystem() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("unit-create-names");
    let err = create_library_component(&dir, "../evil", "x").unwrap_err();
    assert!(
        err.to_string().contains("Invalid component file name"),
        "{err}"
    );
    assert!(!dir.exists());
}

// ── static path / mime / loopback ──────────────────────────────────────────

#[test]
fn resolve_static_path_stays_inside_the_root() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("dist");
    let abs = std::path::absolute(&root).unwrap();
    assert_eq!(
        resolve_static_path(&root, "/assets/app.js").unwrap(),
        abs.join("assets").join("app.js")
    );
    // Plain and percent-encoded dot segments are normalised away.
    assert_eq!(
        resolve_static_path(&root, "/../../package.json").unwrap(),
        abs.join("package.json")
    );
    assert_eq!(
        resolve_static_path(&root, "/%2e%2e/%2e%2e/package.json").unwrap(),
        abs.join("package.json")
    );
    assert_eq!(
        resolve_static_path(&root, "/a\\..\\..\\b").unwrap(),
        abs.join("b")
    );
    assert!(resolve_static_path(&root, "/%E0%A4%A").is_none());
    assert!(resolve_static_path(&root, "/index.html%00.png").is_none());
}

#[test]
fn mime_types_for_build_assets() {
    assert_eq!(mime_type_for("index.html"), "text/html; charset=utf-8");
    assert_eq!(mime_type_for("app.JS"), "text/javascript; charset=utf-8");
    assert_eq!(mime_type_for("app.css"), "text/css; charset=utf-8");
    assert_eq!(
        mime_type_for("data.json"),
        "application/json; charset=utf-8"
    );
    assert_eq!(mime_type_for("icon.svg"), "image/svg+xml");
    assert_eq!(mime_type_for("font.woff2"), "font/woff2");
    assert_eq!(mime_type_for("module.wasm"), "application/wasm");
    assert_eq!(mime_type_for("archive.xyz"), "application/octet-stream");
}

#[test]
fn loopback_hosts() {
    for host in [
        "127.0.0.1",
        "127.0.0.2",
        "127.42.9.9",
        "localhost",
        "LOCALHOST",
        "localhost.",
        "::1",
        "[::1]",
        "0:0:0:0:0:0:0:1",
        "::ffff:127.0.0.1",
        " 127.0.0.1 ",
    ] {
        assert!(is_loopback_host(host), "{host}");
    }
}

#[test]
fn wildcards_and_other_addresses_fail_closed() {
    for host in [
        "0.0.0.0",
        "::",
        "[::]",
        "192.168.1.10",
        "10.0.0.5",
        "128.0.0.1",
        "example.com",
        "myhost.local",
        "localhost.evil.com",
        "127.0.0.256",
        "127.0.0.1.evil.com",
        "",
    ] {
        assert!(!is_loopback_host(host), "{host:?}");
    }
}

// ── HTTP ───────────────────────────────────────────────────────────────────

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.text()))
    }
}

fn parse_response(raw: &[u8]) -> Response {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no response head in {:?}", String::from_utf8_lossy(raw)));
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Response {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

/// Send raw bytes and read until the server closes the connection.
fn raw_exchange(addr: SocketAddr, request: &[u8], then: impl FnOnce(&mut TcpStream)) -> Vec<u8> {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(request).unwrap();
    then(&mut stream);
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    raw
}

fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Response {
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() || method == "POST" {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(body);
    parse_response(&raw_exchange(addr, &bytes, |_| {}))
}

fn get(addr: SocketAddr, path: &str) -> Response {
    request(addr, "GET", path, &[], &[])
}

fn post_json(addr: SocketAddr, body: &Value) -> Response {
    post_raw(addr, body.to_string().as_bytes(), "application/json")
}

fn post_raw(addr: SocketAddr, body: &[u8], content_type: &str) -> Response {
    request(
        addr,
        "POST",
        "/api/library/components",
        &[("Content-Type", content_type)],
        body,
    )
}

struct TestServer {
    addr: SocketAddr,
    handle: ServerHandle,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(config: ServerConfig) -> TestServer {
        // The listener always stays on loopback; `config.host` only drives
        // the write gate, so nothing here touches the LAN.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server::with_listener(config, listener).unwrap();
        let addr = server.local_addr().unwrap();
        let handle = server.handle().unwrap();
        let thread = std::thread::spawn(move || server.run().unwrap());
        TestServer {
            addr,
            handle,
            thread: Some(thread),
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.handle.shutdown();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn config(dist: &Path, library: &Path) -> ServerConfig {
    ServerConfig::new(dist, library)
}

#[test]
fn get_library_returns_the_discovery_payload_with_cache_disabled() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let res = get(server.addr, "/api/library");
    assert_eq!(res.status, 200);
    assert!(
        res.header("content-type")
            .unwrap()
            .contains("application/json")
    );
    assert_eq!(res.header("cache-control"), Some("no-store"));
    let body = res.json();
    let listed: Vec<&str> = body["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        [
            "alpha.component.rhai",
            "nested/beta.component.rhai",
            "zeta.component.rhai"
        ]
    );
    assert!(body["components"][0].get("source").is_some());
    assert!(body["components"][0].get("modifiedAt").is_some());
    // A clean scan keeps the original shape: no `warnings`.
    assert!(body.get("warnings").is_none());
}

#[test]
fn library_rejects_non_get_methods() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let res = request(server.addr, "POST", "/api/library", &[], b"");
    assert_eq!(res.status, 405);
    assert_eq!(res.header("allow"), Some("GET"));
}

#[test]
fn serves_static_files_with_suitable_mime_types() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let js = get(server.addr, "/assets/app.js");
    assert_eq!(js.status, 200);
    assert_eq!(
        js.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(js.text().contains("console.log(\"app\")"));
    let css = get(server.addr, "/assets/app.css");
    assert_eq!(css.header("content-type"), Some("text/css; charset=utf-8"));
}

#[test]
fn serves_index_html_at_the_root_and_for_spa_routes() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let root = get(server.addr, "/");
    assert_eq!(root.status, 200);
    assert!(root.header("content-type").unwrap().contains("text/html"));
    assert!(root.text().contains("<title>app</title>"));
    let spa = get(server.addr, "/runs/abc-123/review");
    assert_eq!(spa.status, 200);
    assert!(spa.text().contains("<title>app</title>"));
}

#[test]
fn missing_asset_like_paths_are_404() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    assert_eq!(get(server.addr, "/assets/missing.js").status, 404);
}

#[test]
fn a_missing_build_answers_503_for_app_routes() {
    let (tmp, library, _) = fixture();
    let server = TestServer::start(config(&tmp.path().join("no-dist"), &library));
    assert_eq!(get(server.addr, "/").status, 503);
    assert_eq!(get(server.addr, "/x.js").status, 404);
    // The API does not need the build.
    assert_eq!(get(server.addr, "/api/library").status, 200);
}

#[test]
fn never_serves_files_outside_the_static_root() {
    let (tmp, library, dist) = fixture();
    fs::write(tmp.path().join("package.json"), "{\"name\":\"openflume\"}").unwrap();
    let server = TestServer::start(config(&dist, &library));
    for path in [
        "/%2e%2e/%2e%2e/package.json",
        "/../../package.json",
        "/..%2f..%2fpackage.json",
        "/assets/../../package.json",
    ] {
        let res = get(server.addr, path);
        // Normalised into dist/, where package.json does not exist.
        assert_eq!(res.status, 404, "{path}");
        assert!(!res.text().contains("openflume"), "{path}");
    }
}

#[cfg(unix)]
#[test]
fn refuses_a_symlinked_file_that_escapes_the_static_root() {
    let (tmp, library, dist) = fixture();
    let secret = tmp.path().join("secret-static.txt");
    fs::write(&secret, "TOP SECRET STATIC CONTENTS\n").unwrap();
    std::os::unix::fs::symlink(&secret, dist.join("leak.txt")).unwrap();
    let server = TestServer::start(config(&dist, &library));
    let res = get(server.addr, "/leak.txt");
    assert_eq!(res.status, 404);
    assert!(!res.text().contains("TOP SECRET"));
}

#[cfg(unix)]
#[test]
fn refuses_files_through_a_symlinked_directory_that_escapes_the_static_root() {
    let (tmp, library, dist) = fixture();
    let outside = tmp.path().join("outside-static");
    write(&outside, "secret.txt", "TOP SECRET DIR CONTENTS\n");
    write(&outside, "index.html", "TOP SECRET INDEX\n");
    std::os::unix::fs::symlink(&outside, dist.join("dirlink")).unwrap();
    let server = TestServer::start(config(&dist, &library));
    for path in [
        "/dirlink/secret.txt",
        "/dirlink/index.html",
        "/dirlink/",
        "/dirlink",
    ] {
        let res = get(server.addr, path);
        assert!(!res.text().contains("TOP SECRET"), "{path}");
        // Extension-less routes fall back to the app shell (never the
        // outside directory's index); files are refused.
        if path.contains('.') {
            assert_eq!(res.status, 404, "{path}");
        } else {
            assert!(res.text().contains("<title>app</title>"), "{path}");
        }
    }
}

#[cfg(unix)]
#[test]
fn still_serves_symlinks_that_resolve_inside_the_static_root() {
    let (_tmp, library, dist) = fixture();
    std::os::unix::fs::symlink(dist.join("assets/app.js"), dist.join("linked-app.js")).unwrap();
    let server = TestServer::start(config(&dist, &library));
    let res = get(server.addr, "/linked-app.js");
    assert_eq!(res.status, 200);
    assert_eq!(
        res.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(res.text().contains("console.log(\"app\")"));
}

#[test]
fn rejects_non_get_head_methods_on_static_paths() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let res = request(server.addr, "DELETE", "/assets/app.js", &[], b"");
    assert_eq!(res.status, 405);
    assert_eq!(res.header("allow"), Some("GET, HEAD"));
}

#[test]
fn head_has_headers_and_no_body() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let res = request(server.addr, "HEAD", "/assets/app.js", &[], b"");
    assert_eq!(res.status, 200);
    assert!(
        res.header("content-length")
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    assert!(res.body.is_empty());
}

#[test]
fn malformed_requests_get_400_and_oversized_heads_431() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let raw = raw_exchange(server.addr, b"NOT HTTP AT ALL\r\n\r\n", |_| {});
    assert_eq!(parse_response(&raw).status, 400);
    let mut big = b"GET / HTTP/1.1\r\nX-Pad: ".to_vec();
    big.extend(std::iter::repeat_n(b'a', 20_000));
    big.extend_from_slice(b"\r\n\r\n");
    let raw = raw_exchange(server.addr, &big, |_| {});
    assert_eq!(parse_response(&raw).status, 431);
}

// ── POST /api/library/components ───────────────────────────────────────────

struct CreateFixture {
    _tmp: TempDir,
    library: PathBuf,
    server: TestServer,
}

fn create_fixture() -> CreateFixture {
    let (tmp, _, dist) = fixture();
    // Intentionally NOT created beforehand: the endpoint must mkdir it.
    let library = tmp.path().join("created-library/components");
    let server = TestServer::start(config(&dist, &library));
    CreateFixture {
        _tmp: tmp,
        library,
        server,
    }
}

#[test]
fn creates_a_component_which_then_appears_in_discovery() {
    let f = create_fixture();
    let source = "// gamma\n";
    let res = post_json(
        f.server.addr,
        &json!({ "fileName": "gamma", "source": source }),
    );
    assert_eq!(res.status, 201);
    assert!(
        res.header("content-type")
            .unwrap()
            .contains("application/json")
    );
    let record = res.json();
    assert_eq!(record["path"], "gamma.component.rhai");
    assert_eq!(record["source"], source);
    assert!(record["modifiedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        fs::read_to_string(f.library.join("gamma.component.rhai")).unwrap(),
        source
    );
    let list = get(f.server.addr, "/api/library").json();
    let listed: Vec<&str> = list["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert!(listed.contains(&"gamma.component.rhai"));
}

#[test]
fn duplicate_names_are_409_and_never_overwrite() {
    let f = create_fixture();
    let original = "// dupe\n";
    assert_eq!(
        post_json(
            f.server.addr,
            &json!({ "fileName": "dupe", "source": original })
        )
        .status,
        201
    );
    let second = post_json(
        f.server.addr,
        &json!({ "fileName": "dupe", "source": "// evil\n" }),
    );
    assert_eq!(second.status, 409);
    assert!(
        second.json()["error"]
            .as_str()
            .unwrap()
            .contains("dupe.component.rhai")
    );
    assert_eq!(
        fs::read_to_string(f.library.join("dupe.component.rhai")).unwrap(),
        original
    );
}

#[test]
fn invalid_and_traversal_names_are_400_and_write_nothing() {
    let f = create_fixture();
    // Make the directory exist so the listing comparison is meaningful.
    assert_eq!(
        post_json(
            f.server.addr,
            &json!({ "fileName": "seed", "source": "// s\n" })
        )
        .status,
        201
    );
    let count = || fs::read_dir(&f.library).unwrap().count();
    let before = count();
    let long = "x".repeat(65);
    for name in [
        "../evil",
        "..",
        "a/b",
        "a\\b",
        "Foo",
        "foo bar",
        "foo_bar",
        "foo.component",
        "-foo",
        "foo-",
        "foo--bar",
        "",
        long.as_str(),
    ] {
        let res = post_json(
            f.server.addr,
            &json!({ "fileName": name, "source": "// x\n" }),
        );
        assert_eq!(res.status, 400, "fileName {name:?}");
        assert!(res.json()["error"].as_str().unwrap().contains("fileName"));
    }
    let after = count();
    assert_eq!(before, after);
    assert!(
        !f.library
            .parent()
            .unwrap()
            .join("evil.component.rhai")
            .exists()
    );
}

#[test]
fn missing_empty_or_wrongly_typed_fields_are_400() {
    let f = create_fixture();
    for body in [
        json!({}),
        json!({ "fileName": "ok-name" }),
        json!({ "source": "// x\n" }),
        json!({ "fileName": "ok-name", "source": "" }),
        json!({ "fileName": "ok-name", "source": 42 }),
        json!({ "fileName": 42, "source": "x" }),
    ] {
        assert_eq!(post_json(f.server.addr, &body).status, 400, "{body}");
    }
    assert!(!f.library.join("ok-name.component.rhai").exists());
}

#[test]
fn malformed_or_non_object_json_is_400() {
    let f = create_fixture();
    for raw in [
        "{\"fileName\": ",
        "not json",
        "[1,2]",
        "null",
        "\"str\"",
        "42",
        "",
    ] {
        let res = post_raw(f.server.addr, raw.as_bytes(), "application/json");
        assert_eq!(res.status, 400, "{raw:?}");
    }
}

#[test]
fn a_utf8_bom_is_tolerated() {
    let f = create_fixture();
    let mut body = vec![0xEF, 0xBB, 0xBF];
    body.extend_from_slice(
        json!({ "fileName": "bom", "source": "// bom\n" })
            .to_string()
            .as_bytes(),
    );
    assert_eq!(
        post_raw(f.server.addr, &body, "application/json").status,
        201
    );
}

#[test]
fn bodies_over_the_256_kib_cap_are_413_and_write_nothing() {
    let f = create_fixture();
    let source = format!("// {}", "x".repeat(MAX_COMPONENT_BODY_BYTES));
    let res = post_json(
        f.server.addr,
        &json!({ "fileName": "too-big", "source": source }),
    );
    assert_eq!(res.status, 413);
    assert!(res.json()["error"].as_str().unwrap().contains("limit"));
    assert!(!f.library.join("too-big.component.rhai").exists());
}

#[test]
fn wrong_content_types_are_415() {
    let f = create_fixture();
    let body = json!({ "fileName": "ct-test", "source": "// x\n" }).to_string();
    let res = post_raw(f.server.addr, body.as_bytes(), "text/plain");
    assert_eq!(res.status, 415);
    assert!(
        res.json()["error"]
            .as_str()
            .unwrap()
            .contains("application/json")
    );
    assert!(!f.library.join("ct-test.component.rhai").exists());
}

#[test]
fn application_json_with_a_charset_parameter_is_accepted() {
    let f = create_fixture();
    let body = json!({ "fileName": "charset-ok", "source": "// c\n" }).to_string();
    let res = post_raw(
        f.server.addr,
        body.as_bytes(),
        "application/json; charset=utf-8",
    );
    assert_eq!(res.status, 201);
    assert_eq!(res.json()["path"], "charset-ok.component.rhai");
}

#[test]
fn only_post_is_allowed_on_the_creation_endpoint() {
    let f = create_fixture();
    for method in ["GET", "PUT", "DELETE"] {
        let res = request(f.server.addr, method, "/api/library/components", &[], b"");
        assert_eq!(res.status, 405, "{method}");
        assert_eq!(res.header("allow"), Some("POST"));
    }
}

#[test]
fn chunked_bodies_are_refused_with_411() {
    let f = create_fixture();
    let raw = raw_exchange(
        f.server.addr,
        b"POST /api/library/components HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
          Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        |_| {},
    );
    assert_eq!(parse_response(&raw).status, 411);
}

#[test]
fn scan_limit_warnings_are_reported_over_http() {
    let tmp = TempDir::new().unwrap();
    let limited = tmp.path().join("limited-library/components");
    write(&limited, "ok.component.rhai", "// ok\n");
    // One byte over the default per-file scan limit.
    write(
        &limited,
        "huge.component.rhai",
        &format!("// {}", "x".repeat(MAX_COMPONENT_FILE_BYTES as usize)),
    );
    let server = TestServer::start(config(&tmp.path().join("dist"), &limited));
    let res = get(server.addr, "/api/library");
    assert_eq!(res.status, 200);
    let body = res.json();
    assert_eq!(body["components"].as_array().unwrap().len(), 1);
    assert_eq!(body["components"][0]["path"], "ok.component.rhai");
    let warnings = body["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("huge.component.rhai")
    );
}

// ── non-loopback write safety ──────────────────────────────────────────────

fn gated(host: &str, allow: bool, library: &Path, dist: &Path) -> TestServer {
    let mut c = config(dist, library);
    c.host = host.to_string();
    c.allow_remote_writes = allow;
    TestServer::start(c)
}

fn post_w(addr: SocketAddr, name: &str) -> Response {
    post_json(addr, &json!({ "fileName": name, "source": "// w\n" }))
}

#[test]
fn creation_stays_enabled_with_the_loopback_default() {
    let (tmp, _, dist) = fixture();
    let lib = tmp.path().join("g/default");
    let server = TestServer::start(config(&dist, &lib));
    assert_eq!(post_w(server.addr, "default-write").status, 201);
}

#[test]
fn creation_is_403_on_a_non_loopback_bind_and_writes_nothing() {
    let (tmp, _, dist) = fixture();
    let lib = tmp.path().join("g/gated");
    let server = gated("0.0.0.0", false, &lib, &dist);
    let res = post_w(server.addr, "gated-write");
    assert_eq!(res.status, 403);
    let err = res.json()["error"].as_str().unwrap().to_string();
    assert!(err.contains("non-loopback"), "{err}");
    assert!(err.contains("ALLOW_REMOTE_WRITES=1"), "{err}");
    assert!(
        !lib.exists(),
        "nothing was created: the library directory is absent"
    );
}

#[test]
fn discovery_and_static_files_work_on_a_non_loopback_bind() {
    let (tmp, _, dist) = fixture();
    let lib = tmp.path().join("g/gated2");
    let server = gated("0.0.0.0", false, &lib, &dist);
    let list = get(server.addr, "/api/library");
    assert_eq!(list.status, 200);
    assert_eq!(list.json()["components"], json!([]));
    let page = get(server.addr, "/");
    assert_eq!(page.status, 200);
    assert!(page.text().contains("<title>app</title>"));
}

#[test]
fn remote_writes_flag_reenables_creation_on_a_non_loopback_bind() {
    let (tmp, _, dist) = fixture();
    let lib = tmp.path().join("g/flag");
    let server = gated("0.0.0.0", true, &lib, &dist);
    let res = post_w(server.addr, "flag-write");
    assert_eq!(res.status, 201);
    assert_eq!(res.json()["path"], "flag-write.component.rhai");
}

#[test]
fn ipv6_loopback_keeps_creation_enabled() {
    let (tmp, _, dist) = fixture();
    let lib = tmp.path().join("g/v6");
    let server = gated("::1", false, &lib, &dist);
    assert_eq!(post_w(server.addr, "v6-write").status, 201);
}

// ── body timeout and abort ─────────────────────────────────────────────────

fn slow_server() -> (TempDir, PathBuf, TestServer) {
    slow_server_with(Duration::from_millis(100))
}

fn slow_server_with(body_timeout: Duration) -> (TempDir, PathBuf, TestServer) {
    let (tmp, _, dist) = fixture();
    let slow = tmp.path().join("slow-library/components");
    let mut c = config(&dist, &slow);
    c.body_timeout = body_timeout;
    let server = TestServer::start(c);
    (tmp, slow, server)
}

#[test]
fn a_stalled_body_times_out_with_408_and_writes_nothing() {
    let (_tmp, slow, server) = slow_server();
    let raw = raw_exchange(
        server.addr,
        b"POST /api/library/components HTTP/1.1\r\nHost: localhost\r\n\
          Content-Type: application/json\r\nContent-Length: 200\r\n\r\n\
          {\"fileName\":\"stalled\",\"source\":\"",
        // ...and then the client just stops sending.
        |_| {},
    );
    let res = parse_response(&raw);
    assert_eq!(res.status, 408);
    assert!(res.text().contains("timed out"));
    assert!(!slow.join("stalled.component.rhai").exists());
}

#[test]
fn a_client_that_aborts_mid_body_leaves_the_server_healthy() {
    let (_tmp, slow, server) = slow_server();
    raw_exchange(
        server.addr,
        b"POST /api/library/components HTTP/1.1\r\nHost: localhost\r\n\
          Content-Type: application/json\r\nContent-Length: 200\r\n\r\n\
          {\"fileName\":\"aborted\",\"source\":\"",
        |s| {
            let _ = s.shutdown(std::net::Shutdown::Both);
        },
    );
    let res = get(server.addr, "/api/library");
    assert_eq!(res.status, 200);
    assert!(!slow.join("aborted.component.rhai").exists());
}

#[test]
fn a_slow_but_complete_body_within_the_budget_is_accepted() {
    // A 20 ms pause against a 5 s budget: the 100 ms budget of the stall
    // tests left too little headroom on a loaded CI runner (macOS answered 408).
    let (_tmp, _slow, server) = slow_server_with(Duration::from_secs(5));
    let body = json!({ "fileName": "slow-ok", "source": "// ok\n" }).to_string();
    let (a, b) = body.split_at(10);
    let head = format!(
        "POST /api/library/components HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let raw = raw_exchange(server.addr, format!("{head}{a}").as_bytes(), |s| {
        std::thread::sleep(Duration::from_millis(20));
        s.write_all(b.as_bytes()).unwrap();
    });
    assert_eq!(parse_response(&raw).status, 201);
}

// ── generic errors ─────────────────────────────────────────────────────────

// Unix only: the failure is provoked by a library path that runs through a
// regular file, which canonicalize reports as ENOTDIR on Unix. Windows reports
// it as ERROR_PATH_NOT_FOUND (io::ErrorKind::NotFound), which the scan
// deliberately treats as an absent, empty library.
#[cfg(unix)]
#[test]
fn a_failing_scan_answers_a_generic_500_with_no_filesystem_details() {
    let (tmp, _, dist) = fixture();
    // A FILE where the library root's parent should be: canonicalize fails
    // with ENOTDIR (not ENOENT), which the scan reports as an error.
    let not_a_dir = tmp.path().join("not-a-dir");
    fs::write(&not_a_dir, "I am a file, not a directory\n").unwrap();
    let server = TestServer::start(config(&dist, &not_a_dir.join("components")));
    let res = get(server.addr, "/api/library");
    assert_eq!(res.status, 500);
    let body = res.json();
    assert_eq!(body["error"], "Failed to scan the component library.");
    let text = body.to_string();
    assert!(!text.contains(tmp.path().to_str().unwrap()));
    assert!(!text.contains("ENOTDIR") && !text.contains("os error"));
}

#[test]
fn shutdown_stops_the_accept_loop() {
    let (_tmp, library, dist) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let addr = server.addr;
    drop(server);
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err());
}

// ── DNS rebinding ──────────────────────────────────────────────────────

#[test]
fn loopback_binds_accept_only_loopback_host_headers() {
    for host in ["127.0.0.1", "localhost", "::1"] {
        for ok in [
            "localhost",
            "localhost:4174",
            "LOCALHOST.:4174",
            "127.0.0.1",
            "127.0.0.1:4174",
            "127.1.2.3:80",
            "[::1]",
            "[::1]:4174",
        ] {
            assert!(host_header_allowed(host, Some(ok)), "{host} / {ok}");
        }
        for bad in [
            "attacker.example",
            "attacker.example:4174",
            "localhost.attacker.example",
            "127.0.0.1.nip.io",
            "192.168.1.10:4174",
            "0.0.0.0:4174",
            "",
        ] {
            assert!(!host_header_allowed(host, Some(bad)), "{host} / {bad}");
        }
        assert!(
            !host_header_allowed(host, None),
            "a missing Host is refused"
        );
    }
}

#[test]
fn non_loopback_binds_accept_any_host_header() {
    for host in ["0.0.0.0", "::", "192.168.1.10"] {
        assert!(host_header_allowed(host, Some("my-pc.local:4174")));
        assert!(host_header_allowed(host, None));
    }
}

#[test]
fn a_rebound_host_header_is_403_on_every_route() {
    let (_tmp, dist, library) = fixture();
    let server = TestServer::start(config(&dist, &library));
    let files_before = fs::read_dir(&library).unwrap().count();
    for path in ["/", "/api/library", "/index.html"] {
        let raw = raw_exchange(
            server.addr,
            format!("GET {path} HTTP/1.1\r\nHost: attacker.example:4174\r\n\r\n").as_bytes(),
            |_| {},
        );
        let res = parse_response(&raw);
        assert_eq!(res.status, 403, "{path}");
        assert!(res.text().contains("DNS rebinding"), "{}", res.text());
    }
    let raw = raw_exchange(
        server.addr,
        b"POST /api/library/components HTTP/1.1\r\nHost: attacker.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
        |_| {},
    );
    assert_eq!(parse_response(&raw).status, 403);
    assert_eq!(
        fs::read_dir(&library).unwrap().count(),
        files_before,
        "a rebound POST writes nothing"
    );
    let raw = raw_exchange(server.addr, b"GET / HTTP/1.1\r\n\r\n", |_| {});
    assert_eq!(parse_response(&raw).status, 403, "no Host header");
    let raw = raw_exchange(
        server.addr,
        b"GET / HTTP/1.1\r\nHost: localhost\r\nHost: attacker.example\r\n\r\n",
        |_| {},
    );
    assert_eq!(parse_response(&raw).status, 400, "duplicate Host header");
    assert_eq!(get(server.addr, "/api/library").status, 200);
}

// ── default directories ────────────────────────────────────────────────

#[test]
fn default_directories_resolve_against_the_enclosing_checkout() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("crates/app")).unwrap();
    fs::write(root.join("crates/app/Cargo.toml"), "").unwrap();
    fs::create_dir_all(root.join("docs/guides")).unwrap();
    for cwd in [root.to_path_buf(), root.join("docs/guides")] {
        assert_eq!(default_dist_dir(&cwd), root.join("crates/app/dist"));
        assert_eq!(default_library_dir(&cwd), root.join("library/components"));
    }
    // Inside crates/app, a finished trunk build in ./dist is that same dir;
    // a ./dist with a build wins anywhere.
    let app = root.join("crates/app");
    assert_eq!(default_dist_dir(&app), root.join("crates/app/dist"));
    fs::create_dir_all(root.join("docs/dist")).unwrap();
    fs::write(root.join("docs/dist/index.html"), "").unwrap();
    assert_eq!(default_dist_dir(&root.join("docs")), root.join("docs/dist"));
}

#[test]
fn default_directories_outside_a_checkout_are_relative_to_the_cwd() {
    let tmp = TempDir::new().unwrap();
    assert_eq!(default_dist_dir(tmp.path()), tmp.path().join("dist"));
    assert_eq!(
        default_library_dir(tmp.path()),
        tmp.path().join("library/components")
    );
}
