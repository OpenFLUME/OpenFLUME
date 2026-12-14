//! Native component-library directory: ports of the `scanLibrary` and
//! `createLibraryComponent` cases of `scripts/__tests__/serve.test.ts`.
#![cfg(not(target_arch = "wasm32"))]

use std::fs;
use std::path::Path;

use openflume_app::platform::{create_library_component_in, resolve_library_dir, scan_library_dir};
use openflume_app::state::component_library::{KEY_LIBRARY_DIR, LibraryCreateError, LibraryScan};
use openflume_app::state::library_scan::*;
use openflume_app::state::persistence::{MemoryStorage, Storage};

fn write(root: &Path, rel: &str, content: &str) {
    let full = root.join(rel);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, content).unwrap();
}

fn paths(s: &LibraryScan) -> Vec<&str> {
    s.entries.iter().map(|e| e.path.as_str()).collect()
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("library/components");
    write(&lib, "zeta.component.rhai", "// zeta\n");
    write(&lib, "alpha.component.rhai", "// alpha\n");
    write(&lib, "nested/beta.component.rhai", "// beta\n");
    write(&lib, "notes.js", "// not a component\n");
    write(
        &lib,
        "legacy.component.js",
        "// the old suffix is ignored\n",
    );
    write(&lib, "README.md", "# docs\n");
    dir
}

#[test]
fn recursively_finds_only_component_rhai_files_sorted_deterministically() {
    let dir = fixture();
    let s = scan_library_dir(
        &dir.path().join("library/components"),
        ScanLimits::default(),
    )
    .unwrap();
    assert_eq!(
        paths(&s),
        [
            "alpha.component.rhai",
            "nested/beta.component.rhai",
            "zeta.component.rhai"
        ]
    );
    assert!(s.warnings.is_empty());
}

#[test]
fn returns_source_and_an_iso_modified_time() {
    let dir = fixture();
    let s = scan_library_dir(
        &dir.path().join("library/components"),
        ScanLimits::default(),
    )
    .unwrap();
    let alpha = s
        .entries
        .iter()
        .find(|e| e.path == "alpha.component.rhai")
        .unwrap();
    assert!(alpha.source.contains("alpha"));
    let m = alpha.modified_at.as_deref().expect("mtime");
    assert!(
        m.len() == 24 && m.ends_with('Z') && m.as_bytes()[10] == b'T',
        "{m}"
    );
}

#[test]
fn a_missing_library_directory_is_an_empty_library() {
    let dir = tempfile::tempdir().unwrap();
    let s = scan_library_dir(&dir.path().join("no-such-dir"), ScanLimits::default()).unwrap();
    assert_eq!(s, LibraryScan::default());
}

#[cfg(unix)]
#[test]
fn blocks_symlink_escapes_outside_the_library_root() {
    let dir = fixture();
    let lib = dir.path().join("library/components");
    let outside = dir.path().join("secret.component.rhai");
    fs::write(&outside, "// secret\n").unwrap();
    std::os::unix::fs::symlink(&outside, lib.join("escape.component.rhai")).unwrap();
    // A directory symlink pointing outside must not be followed either.
    let elsewhere = dir.path().join("elsewhere");
    write(&elsewhere, "hidden.component.rhai", "// hidden\n");
    std::os::unix::fs::symlink(&elsewhere, lib.join("linkdir")).unwrap();
    // A symlink that stays inside is fine.
    std::os::unix::fs::symlink(
        lib.join("alpha.component.rhai"),
        lib.join("inside.component.rhai"),
    )
    .unwrap();
    let s = scan_library_dir(&lib, ScanLimits::default()).unwrap();
    let p = paths(&s);
    assert!(!p.contains(&"escape.component.rhai"), "{p:?}");
    assert!(!p.iter().any(|x| x.contains("hidden")), "{p:?}");
    assert!(
        !s.entries
            .iter()
            .any(|e| e.source.contains("secret") || e.source.contains("hidden"))
    );
    assert!(
        p.contains(&"alpha.component.rhai") && p.contains(&"inside.component.rhai"),
        "{p:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_directory_symlink_cycle_terminates() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    write(&lib, "a.component.rhai", "// a\n");
    std::os::unix::fs::symlink(&lib, lib.join("loop")).unwrap();
    let s = scan_library_dir(&lib, ScanLimits::default()).unwrap();
    assert_eq!(paths(&s), ["a.component.rhai"]);
}

#[test]
fn skips_files_over_the_limit_and_serves_one_exactly_at_it() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "ok.component.rhai", "// ok\n");
    write(
        dir.path(),
        "huge.component.rhai",
        &"x".repeat(MAX_COMPONENT_FILE_BYTES as usize + 1),
    );
    write(
        dir.path(),
        "max.component.rhai",
        &"x".repeat(MAX_COMPONENT_FILE_BYTES as usize),
    );
    let s = scan_library_dir(dir.path(), ScanLimits::default()).unwrap();
    assert_eq!(paths(&s), ["max.component.rhai", "ok.component.rhai"]);
    assert_eq!(s.warnings.len(), 1);
    assert!(s.warnings[0].contains("huge.component.rhai"));
}

#[test]
fn applies_the_count_limit_in_sorted_path_order() {
    let dir = tempfile::tempdir().unwrap();
    for n in ["c", "a", "b"] {
        write(dir.path(), &format!("{n}.component.rhai"), "//\n");
    }
    let limits = ScanLimits {
        max_files: 2,
        ..Default::default()
    };
    let first = scan_library_dir(dir.path(), limits).unwrap();
    assert_eq!(paths(&first), ["a.component.rhai", "b.component.rhai"]);
    assert!(first.warnings[0].contains("first 2 of 3"));
    assert_eq!(scan_library_dir(dir.path(), limits).unwrap(), first);
}

#[test]
fn creates_the_directory_writes_the_file_and_returns_its_record() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("unit-create/components");
    let made = create_library_component_in(&lib, "unit-pump", "// unit\n").unwrap();
    assert_eq!(made.path, "unit-pump.component.rhai");
    assert_eq!(made.source, "// unit\n");
    assert!(made.modified_at.is_some());
    assert_eq!(
        fs::read_to_string(lib.join("unit-pump.component.rhai")).unwrap(),
        "// unit\n"
    );
}

#[test]
fn refuses_to_overwrite_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    create_library_component_in(dir.path(), "unit-pump", "original").unwrap();
    let e = create_library_component_in(dir.path(), "unit-pump", "changed").unwrap_err();
    assert!(matches!(e, LibraryCreateError::Duplicate(_)), "{e}");
    assert_eq!(
        fs::read_to_string(dir.path().join("unit-pump.component.rhai")).unwrap(),
        "original"
    );
}

#[cfg(unix)]
#[test]
fn refuses_to_write_through_a_symlink_at_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, "keep").unwrap();
    let lib = dir.path().join("lib");
    fs::create_dir_all(&lib).unwrap();
    std::os::unix::fs::symlink(&outside, lib.join("evil.component.rhai")).unwrap();
    assert!(create_library_component_in(&lib, "evil", "pwn").is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");
}

#[test]
fn rejects_invalid_names_before_touching_the_filesystem() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("never");
    for bad in ["../evil", "a/b", "Foo", "foo.component.rhai", ""] {
        assert!(
            matches!(
                create_library_component_in(&lib, bad, "x"),
                Err(LibraryCreateError::InvalidName(_))
            ),
            "{bad}"
        );
    }
    assert!(!lib.exists());
}

#[test]
fn the_library_directory_comes_from_the_saved_choice_else_the_default() {
    // LIBRARY_DIR is process-global, so only the unset path is asserted here.
    if std::env::var_os("LIBRARY_DIR").is_some() {
        return;
    }
    let storage = MemoryStorage::default();
    assert_eq!(
        resolve_library_dir(&storage),
        Path::new("library/components")
    );
    storage.set(KEY_LIBRARY_DIR, "/opt/parts").unwrap();
    assert_eq!(resolve_library_dir(&storage), Path::new("/opt/parts"));
}
