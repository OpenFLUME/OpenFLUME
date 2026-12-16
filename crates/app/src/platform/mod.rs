//! Platform services: persistence and file dialogs, abstracted over the native
//! desktop build and the wasm32 web build.
//!
//! The UI and the state layer only see the [`Platform`] trait and the
//! `state::persistence::Storage` it hands out:
//!
//! | service        | native (`cfg(not(wasm32))`)                    | web (`cfg(wasm32)`)                          |
//! | -------------- | ---------------------------------------------- | -------------------------------------------- |
//! | key/value      | files in the config dir (atomic temp + rename) | `window.localStorage`                        |
//! | save `.fn`     | `rfd` save dialog + `std::fs`                  | `Blob` download through an `<a download>`    |
//! | open `.fn`     | `rfd` open dialog + `std::fs`                  | hidden `<input type=file>` + `File.text()`   |
//! | startup link   | `--example <slug>` argument                    | `#example=<slug>` URL fragment               |
//! | open a URL     | `open`/`xdg-open`-free: `ctx.open_url`         | `ctx.open_url`                               |
//!
//! Opening a file is two-step on both targets (`request_open_model`, then poll
//! `take_opened`) because the web file picker is asynchronous; the native
//! implementation simply completes the dialog inside the request.

#[cfg(not(target_arch = "wasm32"))]
mod library_fs;
#[cfg(not(target_arch = "wasm32"))]
mod native;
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

/// How a save ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Written; the string names where (a path, or "downloads").
    Saved(String),
    /// The user dismissed the dialog.
    Cancelled,
    Failed(String),
}

/// What the program was launched with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupArgs {
    /// `--example <slug>` / `#example=<slug>`.
    pub example: Option<String>,
}

pub trait Platform {
    /// A fresh handle onto the persistent key/value store.
    fn storage(&self) -> Box<dyn Storage>;
    /// Ask the user where to save and write `contents` (`filter` names the file
    /// type in the dialog, `ext` is its extension without the dot).
    fn save_text(
        &self,
        suggested_name: &str,
        contents: &str,
        filter: &str,
        ext: &str,
    ) -> SaveOutcome;
    /// Save the model (`.fn`).
    fn save_model(&self, suggested_name: &str, contents: &str) -> SaveOutcome {
        self.save_text(suggested_name, contents, "OpenFLUME model", "fn")
    }
    /// Start the open dialog; the result arrives through [`take_opened`](Self::take_opened).
    /// `ctx` is woken when an asynchronous picker completes.
    fn request_open_model(&self, ctx: &egui::Context);
    /// The file chosen by the last request, once (an `Err` is a read failure).
    fn take_opened(&self) -> Option<Result<OpenedFile, String>>;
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
    /// Start the multi-file picker for `.component.rhai` imports; the files
    /// arrive through [`take_imported`](Self::take_imported).
    fn request_import_components(&self, _ctx: &egui::Context) {}
    fn take_imported(&self) -> Option<PickedFiles> {
        None
    }
    /// Let the user pick the library folder (native only).  Returns the new
    /// location when one was chosen and saved.
    fn choose_library_dir(&self) -> Option<String> {
        None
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
}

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

/// Parse `--example <slug>` / `--example=<slug>` out of an argument list.
pub fn parse_startup_args<I: IntoIterator<Item = String>>(args: I) -> StartupArgs {
    let mut out = StartupArgs::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        if let Some(slug) = arg.strip_prefix("--example=") {
            out.example = Some(slug.to_string());
        } else if arg == "--example" {
            out.example = it.next();
        }
    }
    out
}
