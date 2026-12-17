//! Native platform: files in the per-user config directory, `rfd` dialogs.

use std::future::Future;
use std::path::{Path, PathBuf};

use super::{
    CliToolReply, DialogReply, FileReply, FileRequest, OpenedFile, Platform, StartupArgs, Waker,
    create_library_component_in, resolve_library_dir, scan_library_dir,
};
use crate::state::cli_tool::CliToolAction;
use crate::state::component_library::{
    KEY_LIBRARY_DIR, LibraryCreateError, LibraryScan, LocalComponentSource,
};
use crate::state::library_scan::ScanLimits;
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
}

/// Read a picked file (its name for the banner and the trust prompt).
fn read_picked(path: &Path) -> Result<OpenedFile, String> {
    std::fs::read_to_string(path)
        .map(|text| OpenedFile {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            text,
        })
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Await `dialog` on a helper thread and send what `finish` makes of its
/// answer.  The dialog future must be created on the UI thread (macOS opens
/// it there, as a sheet of the window, and returns at once); only the
/// waiting and the file I/O move off it.  If the thread cannot be started,
/// the dropped reply reads as Cancel.
fn await_dialog<T: Send + 'static>(
    dialog: impl Future<Output = T> + Send + 'static,
    reply: DialogReply,
    finish: impl FnOnce(T) -> FileReply + Send + 'static,
) {
    let _ = std::thread::Builder::new()
        .name("file-dialog".into())
        .spawn(move || reply.send(finish(pollster::block_on(dialog))));
}

impl NativePlatform {
    pub fn new(storage_dir: PathBuf, args: StartupArgs) -> Self {
        NativePlatform { storage_dir, args }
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

    fn solver_backend(
        &self,
        wake: super::Waker,
    ) -> Box<dyn crate::state::solver_runner::SolveBackend> {
        Box::new(super::solve_native::ThreadBackend::new(wake))
    }

    fn open_dialog(&self, request: FileRequest, reply: DialogReply) {
        match request {
            FileRequest::OpenModel => await_dialog(
                rfd::AsyncFileDialog::new()
                    .set_title("Open model")
                    .add_filter("OpenFLUME model", &["fn", "json"])
                    .pick_file(),
                reply,
                |picked| match picked {
                    Some(file) => FileReply::Opened(read_picked(file.path())),
                    None => FileReply::Cancelled,
                },
            ),
            FileRequest::ImportComponents => await_dialog(
                rfd::AsyncFileDialog::new()
                    .set_title("Import components")
                    .add_filter("OpenFLUME component", &["rhai"])
                    .pick_files(),
                reply,
                |picked| match picked {
                    Some(files) => {
                        FileReply::Imported(files.iter().map(|f| read_picked(f.path())).collect())
                    }
                    None => FileReply::Cancelled,
                },
            ),
            FileRequest::Save {
                suggested_name,
                contents,
                filter,
                ext,
            } => await_dialog(
                rfd::AsyncFileDialog::new()
                    .set_title("Save")
                    .set_file_name(suggested_name)
                    .add_filter(filter, &[ext])
                    .save_file(),
                reply,
                move |picked| match picked {
                    Some(file) => {
                        let path = file.path();
                        FileReply::Saved(
                            std::fs::write(path, contents)
                                .map(|()| path.display().to_string())
                                .map_err(|e| format!("cannot write {}: {e}", path.display())),
                        )
                    }
                    None => FileReply::Cancelled,
                },
            ),
            FileRequest::LibraryFolder => {
                let storage = FileStorage::new(self.storage_dir.clone());
                await_dialog(
                    rfd::AsyncFileDialog::new()
                        .set_title("Component library folder")
                        .pick_folder(),
                    reply,
                    move |picked| {
                        let Some(dir) = picked else {
                            return FileReply::Cancelled;
                        };
                        let text = dir.path().display().to_string();
                        FileReply::LibraryFolder(
                            storage
                                .set(KEY_LIBRARY_DIR, &text)
                                .map(|()| text.clone())
                                .map_err(|e| format!("cannot remember {text}: {e}")),
                        )
                    },
                )
            }
        }
    }

    fn startup_args(&self) -> StartupArgs {
        self.args.clone()
    }

    fn startup_file(&self) -> Option<Result<OpenedFile, String>> {
        self.args.file.as_deref().map(|p| read_picked(Path::new(p)))
    }

    fn take_opened_files(&self) -> Vec<Result<OpenedFile, String>> {
        openflume_macos_open::take()
            .iter()
            .map(|p| read_picked(p))
            .collect()
    }

    fn watch_opened_files(&self, wake: Waker) {
        openflume_macos_open::set_waker(wake);
    }

    fn cli_tool(&self, action: CliToolAction, wake: Waker) -> CliToolReply {
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(target_os = "macos")]
        {
            // On a helper thread: the administrator prompt waits for the user.
            // If the thread cannot start, the dropped sender reads as a failure.
            let _ = std::thread::Builder::new()
                .name("cli-tool".into())
                .spawn(move || {
                    let answer = match std::env::current_exe() {
                        Ok(exe) => crate::state::cli_tool::run(&macos::Host, action, &exe),
                        Err(e) => Err(format!("Failed to locate the running app: {e}")),
                    };
                    let _ = tx.send(answer);
                    wake();
                });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = action;
            let note = if cfg!(windows) {
                crate::state::cli_tool::NOTE_WINDOWS
            } else {
                crate::state::cli_tool::NOTE_LINUX
            };
            let _ = tx.send(Ok(note.to_string()));
            wake();
        }
        rx
    }

    fn library_location(&self) -> String {
        resolve_library_dir(&FileStorage::new(self.storage_dir.clone()))
            .display()
            .to_string()
    }

    fn scan_library(&self) -> Result<LibraryScan, String> {
        let dir = resolve_library_dir(&FileStorage::new(self.storage_dir.clone()));
        scan_library_dir(&dir, ScanLimits::default())
    }

    fn create_library_component(
        &self,
        stem: &str,
        source: &str,
    ) -> Result<LocalComponentSource, LibraryCreateError> {
        let dir = resolve_library_dir(&FileStorage::new(self.storage_dir.clone()));
        create_library_component_in(&dir, stem, source)
    }
}

/// The macOS [`CliToolHost`](crate::state::cli_tool::CliToolHost): the real
/// file system, and `osascript` for the administrator prompt.
#[cfg(target_os = "macos")]
mod macos {
    use std::path::Path;
    use std::process::Command;

    use crate::state::cli_tool::{AdminError, CliToolHost, LinkState, admin_script};

    pub struct Host;

    impl CliToolHost for Host {
        fn link_state(&self, path: &Path) -> LinkState {
            match std::fs::symlink_metadata(path) {
                Err(_) => LinkState::Missing,
                Ok(m) if m.file_type().is_symlink() => {
                    std::fs::read_link(path).map_or(LinkState::Other, LinkState::Symlink)
                }
                Ok(_) => LinkState::Other,
            }
        }

        fn is_file(&self, path: &Path) -> bool {
            path.is_file()
        }

        fn symlink(&self, target: &Path, link: &Path) -> std::io::Result<()> {
            std::os::unix::fs::symlink(target, link)
        }

        fn remove_link(&self, link: &Path) -> std::io::Result<()> {
            std::fs::remove_file(link)
        }

        fn run_as_admin(&self, command: &str) -> Result<(), AdminError> {
            let out = Command::new("/usr/bin/osascript")
                .arg("-e")
                .arg(admin_script(command))
                .output()
                .map_err(|e| AdminError::Failed(format!("cannot run osascript: {e}")))?;
            if out.status.success() {
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&out.stderr);
            // AppleScript error -128: the user dismissed the prompt.
            if stderr.contains("(-128)") {
                Err(AdminError::Canceled)
            } else {
                Err(AdminError::Failed(stderr.trim().to_string()))
            }
        }
    }
}
