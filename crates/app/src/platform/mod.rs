//! Platform services: persistence and file dialogs, abstracted over the native
//! desktop build and the wasm32 web build.
//!
//! The UI and the state layer only see the [`Platform`] trait and the
//! `state::persistence::Storage` it hands out:
//!
//! | service        | native (`cfg(not(wasm32))`)                    | web (`cfg(wasm32)`)                          |
//! | -------------- | ---------------------------------------------- | -------------------------------------------- |
//! | key/value      | files in the config dir (atomic temp + rename) | `window.localStorage`                        |
//! | save `.fn`     | `rfd` async save dialog + `std::fs`            | `Blob` download through an `<a download>`    |
//! | open `.fn`     | `rfd` async open dialog + `std::fs`            | hidden `<input type=file>` + `File.text()`   |
//! | startup link   | `--example <slug>` argument                    | `#example=<slug>` URL fragment               |
//! | open a URL     | `open`/`xdg-open`-free: `ctx.open_url`         | `ctx.open_url`                               |
//!
//! Every file dialog is asynchronous on both targets, so the UI keeps
//! drawing while one is open: the shell asks with
//! [`Platform::open_dialog`], and the answer comes back through the
//! [`DialogReply`] it handed over, which [`FileDialogs`] polls once per
//! frame.  Natively the `rfd` dialog is started on the UI thread (macOS
//! opens it as a sheet of the window) and awaited, together with the file
//! I/O, on a helper thread; on the web the browser's own pickers and
//! downloads answer from its event loop.

#[cfg(not(target_arch = "wasm32"))]
mod library_fs;
#[cfg(not(target_arch = "wasm32"))]
mod native;
pub mod picker;
#[cfg(not(target_arch = "wasm32"))]
pub mod solve_native;
#[cfg(target_arch = "wasm32")]
pub mod solve_web;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use library_fs::{create_library_component_in, resolve_library_dir, scan_library_dir};
#[cfg(not(target_arch = "wasm32"))]
pub use native::{FileStorage, NativePlatform};
#[cfg(target_arch = "wasm32")]
pub use web::{LocalStorageBackend, WebPlatform};

use crate::state::cli_tool::CliToolAction;
use crate::state::component_library::{
    LibraryCreateError, LibraryScan, LocalComponentSource, create_stored_component,
    scan_bundled_and_stored,
};
use crate::state::persistence::Storage;
use crate::state::solver_runner::{InlineBackend, SolveBackend};

/// The window and Dock icon of the native app: the OpenFLUME "O" mark
/// (`assets/icon-256.png`, rendered from `docs/public/favicon.svg` by
/// `tools/render-app-icon.py`).  `None` only if the embedded PNG were
/// corrupt; the window then keeps eframe's default icon.
#[cfg(not(target_arch = "wasm32"))]
pub fn window_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon-256.png")).ok()
}

/// Wakes the UI thread when a background event is ready.
pub type Waker = std::sync::Arc<dyn Fn() + Send + Sync>;

/// A file the user opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedFile {
    pub name: String,
    pub text: String,
}

/// The files of a multi-file pick (a read failure is an `Err` entry).
pub type PickedFiles = Vec<Result<OpenedFile, String>>;

/// A file dialog the shell asks the platform for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRequest {
    /// Pick a model (`.fn`) or a runs sidecar, and read it.
    OpenModel,
    /// Pick `.component.rhai` files for the library, and read them.
    ImportComponents,
    /// Ask where to save `contents` and write it (`filter` names the file
    /// type in the dialog, `ext` is its extension without the dot).
    Save {
        suggested_name: String,
        contents: String,
        filter: &'static str,
        ext: &'static str,
    },
    /// Pick the component library folder and remember it (native only).
    LibraryFolder,
}

/// How a file dialog ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileReply {
    /// The user dismissed it (or the platform has no such dialog).
    Cancelled,
    /// The picked model (an `Err` is a read failure).
    Opened(Result<OpenedFile, String>),
    Imported(PickedFiles),
    /// Written: where (a path, or "downloads"), or why not.
    Saved(Result<String, String>),
    /// The library folder chosen and saved, or why it could not be saved.
    LibraryFolder(Result<String, String>),
}

/// Where a platform sends the answer to one dialog, from any thread.
/// Dropping it unanswered counts as Cancel.
pub struct DialogReply {
    tx: std::sync::mpsc::Sender<FileReply>,
    wake: Option<egui::Context>,
}

impl DialogReply {
    /// A reply slot and the receiver its answer arrives on; `wake` is
    /// repainted when it does.
    pub fn channel(
        wake: Option<egui::Context>,
    ) -> (DialogReply, std::sync::mpsc::Receiver<FileReply>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (DialogReply { tx, wake }, rx)
    }

    /// Answer the dialog and wake the UI.
    pub fn send(self, reply: FileReply) {
        // The shell may have gone away (window closed): nobody to tell.
        let _ = self.tx.send(reply);
        if let Some(ctx) = &self.wake {
            ctx.request_repaint();
        }
    }
}

/// The one file dialog the shell has open, and what its answer is for
/// (`P`).  A second request while one is open is dropped: the platforms'
/// dialogs are modal, and two answers racing for the model would be a bug.
pub struct FileDialogs<P> {
    open: Option<(P, std::sync::mpsc::Receiver<FileReply>)>,
    wake: Option<egui::Context>,
}

impl<P> Default for FileDialogs<P> {
    fn default() -> Self {
        FileDialogs {
            open: None,
            wake: None,
        }
    }
}

impl<P> FileDialogs<P> {
    /// The context to repaint when an answer arrives.
    pub fn set_wake(&mut self, ctx: &egui::Context) {
        if self.wake.is_none() {
            self.wake = Some(ctx.clone());
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Ask `platform` for a dialog, unless one is already open.  Returns
    /// whether it was asked.
    pub fn open(&mut self, platform: &dyn Platform, purpose: P, request: FileRequest) -> bool {
        if self.open.is_some() {
            return false;
        }
        let (reply, rx) = DialogReply::channel(self.wake.clone());
        self.open = Some((purpose, rx));
        platform.open_dialog(request, reply);
        true
    }

    /// The open dialog's answer, once it has arrived.
    pub fn poll(&mut self) -> Option<(P, FileReply)> {
        let (_, rx) = self.open.as_ref()?;
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => FileReply::Cancelled,
        };
        let (purpose, _) = self.open.take()?;
        Some((purpose, reply))
    }
}

/// What the program was launched with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupArgs {
    /// `--example <slug>` / `#example=<slug>`.
    pub example: Option<String>,
    /// The first argument that is not an option: a model file to open
    /// (native only).
    pub file: Option<String>,
}

pub trait Platform {
    /// A fresh handle onto the persistent key/value store.
    fn storage(&self) -> Box<dyn Storage>;
    /// Open a file dialog.  The answer goes to `reply` after this call has
    /// returned, so the UI keeps running while the dialog is open (see the
    /// module docs).  The default has no dialogs: it cancels.
    fn open_dialog(&self, _request: FileRequest, reply: DialogReply) {
        reply.send(FileReply::Cancelled);
    }
    /// Command-line / URL arguments.
    fn startup_args(&self) -> StartupArgs;
    /// Where the component library comes from, for display.
    fn library_location(&self) -> String {
        "this browser (bundled components and stored imports)".into()
    }
    /// Scan the component library.  The default is the web library: the bundled
    /// components plus the user's stored imports.
    fn scan_library(&self) -> Result<LibraryScan, String> {
        Ok(scan_bundled_and_stored(self.storage().as_ref()))
    }
    /// Create `<stem>.component.rhai` in the library, never overwriting.
    fn create_library_component(
        &self,
        stem: &str,
        source: &str,
    ) -> Result<LocalComponentSource, LibraryCreateError> {
        create_stored_component(self.storage().as_ref(), stem, source)
    }
    /// Where solves execute.  `wake` is called (from any thread) whenever an
    /// event is ready, so the UI repaints without user input.  The default
    /// solves synchronously on the calling thread (tests, headless runs).
    fn solver_backend(&self, _wake: Waker) -> Box<dyn SolveBackend> {
        Box::new(InlineBackend::default())
    }
    /// Remove the startup link from the URL so a reload does not re-apply it
    /// (web only; a no-op natively).
    fn clear_startup_link(&self) {}
    /// The model file named on the command line (a double-click on a `.fn`
    /// file on Windows and Linux), read.  `None` when there is none.
    fn startup_file(&self) -> Option<Result<OpenedFile, String>> {
        None
    }
    /// The model files the system asked to open since the last call (the
    /// macOS Finder, at launch or while running), read.  The default has none.
    fn take_opened_files(&self) -> Vec<Result<OpenedFile, String>> {
        Vec::new()
    }
    /// Call `wake` when the system hands over files to open.
    fn watch_opened_files(&self, _wake: Waker) {}
    /// **Install command-line tool** and its inverse (`state::cli_tool`).
    /// The answer arrives on the returned channel, `Ok` for the notice line
    /// and `Err` for the error banner, and `wake` is called when it does:
    /// the macOS password prompt must not block the window.  The default
    /// answers at once with the browser's note.
    fn cli_tool(&self, _action: CliToolAction, wake: Waker) -> CliToolReply {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Ok(crate::state::cli_tool::NOTE_WEB.to_string()));
        wake();
        rx
    }
}

/// Where the answer of [`Platform::cli_tool`] arrives.
pub type CliToolReply = std::sync::mpsc::Receiver<Result<String, String>>;

/// The platform of the current build target.
pub fn current() -> Box<dyn Platform> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        Box::new(NativePlatform::from_env())
    }
    #[cfg(target_arch = "wasm32")]
    {
        Box::new(WebPlatform::new())
    }
}

/// Parse `--example <slug>` / `--example=<slug>` and a model file path out
/// of an argument list.  Other options (`--specimen`, the `-psn_…` process
/// serial number old macOS versions pass) are skipped.
pub fn parse_startup_args<I: IntoIterator<Item = String>>(args: I) -> StartupArgs {
    let mut out = StartupArgs::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        if let Some(slug) = arg.strip_prefix("--example=") {
            out.example = Some(slug.to_string());
        } else if arg == "--example" {
            out.example = it.next();
        } else if !arg.starts_with('-') && out.file.is_none() {
            out.file = Some(arg);
        }
    }
    out
}
