//! Native platform: files in the per-user config directory, `rfd` dialogs.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use super::{OpenedFile, Platform, SaveOutcome, StartupArgs};
use crate::state::persistence::{Storage, StorageError};

/// Key/value storage backed by one file per key in a directory.
///
/// Writes are atomic (temp file + rename) so a crash mid-write cannot corrupt
/// the autosave.  The directory is `$OPENFLUME_CONFIG_DIR` when set (used by
/// tests and portable installs), else `<user config dir>/OpenFLUME`.
#[derive(Debug, Clone)]
pub struct FileStorage {
    dir: PathBuf,
}

impl FileStorage {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        FileStorage { dir: dir.into() }
    }

    /// The default directory for this user.
    pub fn default_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("OPENFLUME_CONFIG_DIR") {
            return PathBuf::from(dir);
        }
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("OpenFLUME")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Keys are the web build's `fluids-network-…` names: already file-safe, but
    /// anything else is reduced to `[A-Za-z0-9._-]` so a key can never escape the
    /// directory.
    fn path_for(&self, key: &str) -> PathBuf {
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.dir.join(format!("{safe}.json"))
    }
}

impl Storage for FileStorage {
    fn get(&self, key: &str) -> Option<String> {
        std::fs::read_to_string(self.path_for(key)).ok()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        let fail = |what: &str, e: std::io::Error| StorageError(format!("{what}: {e}"));
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| fail("cannot create the config directory", e))?;
        let path = self.path_for(key);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, value).map_err(|e| fail("cannot write the autosave", e))?;
        std::fs::rename(&tmp, &path).map_err(|e| fail("cannot replace the autosave", e))
    }

    fn remove(&self, key: &str) {
        let _ = std::fs::remove_file(self.path_for(key));
    }
}

pub struct NativePlatform {
    storage_dir: PathBuf,
    args: StartupArgs,
    opened: RefCell<Option<Result<OpenedFile, String>>>,
}

impl NativePlatform {
    pub fn new(storage_dir: PathBuf, args: StartupArgs) -> Self {
        NativePlatform {
            storage_dir,
            args,
            opened: RefCell::new(None),
        }
    }

    pub fn from_env() -> Self {
        NativePlatform::new(
            FileStorage::default_dir(),
            super::parse_startup_args(std::env::args().skip(1)),
        )
    }
}

impl Platform for NativePlatform {
    fn storage(&self) -> Box<dyn Storage> {
        Box::new(FileStorage::new(self.storage_dir.clone()))
    }

    fn save_text(
        &self,
        suggested_name: &str,
        contents: &str,
        filter: &str,
        ext: &str,
    ) -> SaveOutcome {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save")
            .set_file_name(suggested_name)
            .add_filter(filter, &[ext])
            .save_file()
        else {
            return SaveOutcome::Cancelled;
        };
        match std::fs::write(&path, contents) {
            Ok(()) => SaveOutcome::Saved(path.display().to_string()),
            Err(e) => SaveOutcome::Failed(format!("cannot write {}: {e}", path.display())),
        }
    }

    fn request_open_model(&self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Open model")
            .add_filter("OpenFLUME model", &["fn", "json"])
            .pick_file()
        else {
            return;
        };
        let result = std::fs::read_to_string(&path)
            .map(|text| OpenedFile {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                text,
            })
            .map_err(|e| format!("cannot read {}: {e}", path.display()));
        *self.opened.borrow_mut() = Some(result);
        ctx.request_repaint();
    }

    fn take_opened(&self) -> Option<Result<OpenedFile, String>> {
        self.opened.borrow_mut().take()
    }

    fn startup_args(&self) -> StartupArgs {
        self.args.clone()
    }
}
