//! The native component library: a directory of `*.component.rhai` files
//! (port of `scanLibrary` / `createLibraryComponent` in `scripts/serve.ts`).
//!
//! Guarantees, kept from the companion server:
//!
//! * the scan is **deterministic** and **bounded** (see
//!   [`library_scan`](crate::state::library_scan));
//! * **symlink escapes are blocked**: every directory and file is resolved to
//!   its real path and must live inside the real library root; the file is read
//!   through that real path, and directory cycles are guarded;
//! * a missing library directory is simply an empty library;
//! * files that vanish or become unreadable mid-scan are skipped;
//! * creation is **exclusive** (`O_CREAT|O_EXCL`): anything already at the
//!   target, file or symlink, is a conflict and nothing is overwritten.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::state::component_library::{
    COMPONENT_SUFFIX, DEFAULT_LIBRARY_DIR, KEY_LIBRARY_DIR, LIBRARY_DIR_ENV, LibraryCreateError,
    LibraryScan, LocalComponentSource, check_new_component,
};
use crate::state::library_scan::{Candidate, CandidateSet, ScanLimits};
use crate::state::persistence::Storage;
use crate::state::provenance::iso_timestamp;

/// Where the library lives: `$LIBRARY_DIR`, else the saved folder choice, else
/// `library/components` under the working directory.
pub fn resolve_library_dir(storage: &dyn Storage) -> PathBuf {
    if let Some(dir) = std::env::var_os(LIBRARY_DIR_ENV).filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(dir) = storage
        .get(KEY_LIBRARY_DIR)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(dir);
    }
    PathBuf::from(DEFAULT_LIBRARY_DIR)
}

fn within(root: &Path, candidate: &Path) -> bool {
    candidate.starts_with(root)
}

fn modified_iso(meta: &std::fs::Metadata) -> Option<String> {
    let since = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(iso_timestamp(since.as_millis() as i64))
}

struct Found {
    real: PathBuf,
    modified: Option<String>,
}

fn walk(dir: &Path, root: &Path, visited: &mut HashSet<PathBuf>, set: &mut CandidateSet<Found>) {
    let Ok(real_dir) = dir.canonicalize() else {
        return; // dangling symlink or unreadable directory
    };
    if !within(root, &real_dir) || !visited.insert(real_dir) {
        return; // symlink escape or cycle
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            walk(&path, root, visited, set);
            continue;
        }
        let name = entry.file_name();
        if !(file_type.is_file() || file_type.is_symlink())
            || !name.to_string_lossy().ends_with(COMPONENT_SUFFIX)
        {
            continue;
        }
        // Containment of the real target blocks symlink escapes.
        let Ok(real) = path.canonicalize() else {
            continue;
        };
        if !within(root, &real) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&real) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        set.push(Candidate {
            rel,
            size: meta.len(),
            payload: Found {
                real,
                modified: modified_iso(&meta),
            },
        });
    }
}

/// Recursively collect every `*.component.rhai` under `dir`, bounded by `limits`.
pub fn scan_library_dir(dir: &Path, limits: ScanLimits) -> Result<LibraryScan, String> {
    let root = match dir.canonicalize() {
        Ok(root) => root,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(LibraryScan::default()),
        Err(e) => return Err(format!("cannot read {}: {e}", dir.display())),
    };
    if !root.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let mut set = CandidateSet::new(limits);
    walk(&root, &root, &mut HashSet::new(), &mut set);
    Ok(set.finish(|c| {
        std::fs::read_to_string(&c.payload.real)
            .ok()
            .map(|source| (source, c.payload.modified.clone()))
    }))
}

/// Create `<stem>.component.rhai` directly under `dir` (created when missing),
/// never overwriting.
pub fn create_library_component_in(
    dir: &Path,
    stem: &str,
    source: &str,
) -> Result<LocalComponentSource, LibraryCreateError> {
    use std::io::Write;
    check_new_component(stem, source)?;
    std::fs::create_dir_all(dir).map_err(|e| LibraryCreateError::Io(e.to_string()))?;
    let path = format!("{stem}{COMPONENT_SUFFIX}");
    let target = dir.join(&path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                LibraryCreateError::Duplicate(format!("Component \"{path}\" already exists."))
            } else {
                LibraryCreateError::Io(e.to_string())
            }
        })?;
    file.write_all(source.as_bytes())
        .map_err(|e| LibraryCreateError::Io(e.to_string()))?;
    let modified_at = std::fs::metadata(&target)
        .ok()
        .and_then(|m| modified_iso(&m));
    Ok(LocalComponentSource {
        path,
        source: source.to_string(),
        modified_at,
    })
}
