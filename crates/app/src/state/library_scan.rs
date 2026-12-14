//! Bounds on a component-library scan (port of the `scanLibrary` limits in
//! `scripts/serve.ts`).
//!
//! A library directory is untrusted input: a huge or hostile one must not
//! exhaust memory.  The same bounds apply to every source of components
//! (a directory, the browser's stored imports):
//!
//! * a file over 256 KiB is skipped;
//! * at most 256 files are listed;
//! * at most 4 MiB of source is returned in aggregate (by the size the
//!   directory reported, counted only for files that read successfully).
//!
//! The result is **deterministic**: candidates are ordered by relative POSIX
//! path in UTF-16 code-unit order *before* any limit is applied, so the same
//! library always yields the same listing, the same skips and the same
//! warnings regardless of directory-enumeration order.  Every skip is reported
//! in `warnings`.

use super::component_library::{LibraryScan, LocalComponentSource};
use super::provenance::js_str_cmp;

/// Per-file source size cap applied during discovery (256 KiB).
pub const MAX_COMPONENT_FILE_BYTES: u64 = 256 * 1024;
/// Maximum number of component files one scan returns.
pub const MAX_LIBRARY_COMPONENTS: usize = 256;
/// Maximum aggregate source bytes one scan returns (4 MiB).
pub const MAX_LIBRARY_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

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

/// A discovered file, before its source is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate<T> {
    /// POSIX path relative to the library root (display and sort key).
    pub rel: String,
    /// Size in bytes as the directory reports it.
    pub size: u64,
    /// Whatever the caller needs to read the file (a real path, a stored
    /// string, …).
    pub payload: T,
}

/// Collects candidates while keeping only the lexicographically first
/// `max_files`, so memory stays bounded however large the tree is.
#[derive(Debug)]
pub struct CandidateSet<T> {
    limits: ScanLimits,
    kept: Vec<Candidate<T>>,
    seen: usize,
}

impl<T> CandidateSet<T> {
    pub fn new(limits: ScanLimits) -> Self {
        CandidateSet {
            limits,
            kept: Vec::new(),
            seen: 0,
        }
    }

    pub fn push(&mut self, candidate: Candidate<T>) {
        self.seen += 1;
        if self.limits.max_files == 0 {
            return;
        }
        let at = self
            .kept
            .partition_point(|c| js_str_cmp(&c.rel, &candidate.rel).is_lt());
        self.kept.insert(at, candidate);
        self.kept.truncate(self.limits.max_files);
    }

    /// Apply the per-file and aggregate limits, reading each surviving
    /// candidate through `read` (`None` = vanished or unreadable mid-scan:
    /// skipped silently, like the companion server did).  `read` returns the
    /// source and an optional modification time.
    pub fn finish(
        self,
        mut read: impl FnMut(&Candidate<T>) -> Option<(String, Option<String>)>,
    ) -> LibraryScan {
        let ScanLimits {
            max_file_bytes,
            max_files,
            max_total_bytes,
        } = self.limits;
        let mut warnings = Vec::new();
        if self.seen > max_files {
            warnings.push(format!(
                "Component count limit: only the first {max_files} of {} component files \
                 (sorted by path) are listed.",
                self.seen
            ));
        }
        let mut entries = Vec::new();
        let mut total: u64 = 0;
        let count = self.kept.len();
        for (i, candidate) in self.kept.iter().enumerate() {
            if candidate.size > max_file_bytes {
                warnings.push(format!(
                    "\"{}\" is {} bytes, over the {max_file_bytes}-byte per-file limit \u{2014} skipped.",
                    candidate.rel, candidate.size
                ));
                continue;
            }
            if total + candidate.size > max_total_bytes {
                warnings.push(format!(
                    "Aggregate size limit: the {max_total_bytes}-byte cap was reached, so this and \
                     {} later component file(s) are omitted.",
                    count - i - 1
                ));
                break;
            }
            if let Some((source, modified_at)) = read(candidate) {
                total += candidate.size;
                entries.push(LocalComponentSource {
                    path: candidate.rel.clone(),
                    source,
                    modified_at,
                });
            }
        }
        LibraryScan { entries, warnings }
    }
}
