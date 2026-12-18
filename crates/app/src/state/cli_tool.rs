//! **Install command-line tool**: puts the `openflume` command on the PATH
//! from the desktop app.
//!
//! On macOS the app bundle carries the CLI next to the editor
//! (`OpenFLUME.app/Contents/MacOS/openflume`), and the command is a
//! symbolic link to it at [`LINK`]. `/usr/local/bin` is on the default PATH
//! of every macOS shell, but on Apple silicon it may not exist and is
//! usually owned by root, so a link the user cannot write is made through
//! the system administrator prompt. The Windows installer and the Linux
//! package put the command on the PATH themselves.
//!
//! The decisions live here, over a [`CliToolHost`] that does the file
//! system work and the privilege escalation, so they are tested without
//! touching either.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where the `openflume` command is linked on macOS.
pub const LINK: &str = "/usr/local/bin/openflume";

/// The file name of the CLI inside the bundle, next to the editor.
const CLI_NAME: &str = "openflume";

/// What the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliToolAction {
    Install,
    Uninstall,
}

/// The answer for Windows, whose installer adds the program folder to the PATH.
pub const NOTE_WINDOWS: &str = "The OpenFLUME installer adds openflume.exe to your PATH. \
     Open a new terminal and run openflume --version.";

/// The answer for Linux, where the .deb package installs /usr/bin/openflume.
pub const NOTE_LINUX: &str = "The OpenFLUME .deb package installs the openflume command in /usr/bin. \
     With the AppImage, download the command-line archive from the release page.";

/// The answer when the app does not run from an app bundle (`cargo run`).
pub const NOT_BUNDLED: &str = "Install command-line tool works in OpenFLUME.app. \
     This copy does not run from an app bundle; build the command with \
     cargo install --path crates/cli.";

/// The answer in the browser.
pub const NOTE_WEB: &str = "The openflume command comes with the desktop app, \
     or as an archive from the release page.";

/// What is at a path, without following a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkState {
    Missing,
    /// A symbolic link and its target.
    Symlink(PathBuf),
    /// A file or directory that is not a symbolic link.
    Other,
}

/// How a command run as administrator ended, when it did not succeed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminError {
    /// The user dismissed the password prompt.
    Canceled,
    Failed(String),
}

/// The file system and the privilege escalation.
pub trait CliToolHost {
    fn link_state(&self, path: &Path) -> LinkState;
    fn is_file(&self, path: &Path) -> bool;
    fn symlink(&self, target: &Path, link: &Path) -> std::io::Result<()>;
    fn remove_link(&self, link: &Path) -> std::io::Result<()>;
    /// Run a `/bin/sh` command line as administrator (on macOS, through
    /// `osascript` and the system password prompt).
    fn run_as_admin(&self, command: &str) -> Result<(), AdminError>;
}

/// The CLI inside the bundle the editor `exe` runs from, or `None` when the
/// editor is not at `<name>.app/Contents/MacOS/<exe>`.
pub fn bundled_cli(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app";
    is_bundle.then(|| macos.join(CLI_NAME))
}

/// Whether a link target is the CLI of an app bundle: this one, or another
/// copy of the app that was moved or renamed.
fn is_bundle_cli(target: &Path) -> bool {
    bundled_cli(target).as_deref() == Some(target)
}

/// The answer when the app runs from the disk image or from Gatekeeper's
/// randomized copy (App Translocation): a link there breaks as soon as the
/// image is ejected or the app quits.
pub const MOVE_FIRST: &str = "Move OpenFLUME to the Applications folder and open it from there, \
     then install the command-line tool.";

/// Whether the bundle runs from a mounted volume or a translocated copy.
fn is_transient(cli: &Path) -> bool {
    cli.starts_with("/Volumes") || cli.to_string_lossy().contains("/AppTranslocation/")
}

/// Quote `path` for `/bin/sh`.
pub fn sh_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// The AppleScript that runs `command` as administrator.
pub fn admin_script(command: &str) -> String {
    let literal = command.replace('\\', r"\\").replace('"', "\\\"");
    format!("do shell script \"{literal}\" with administrator privileges")
}

/// Whether a direct attempt failed in a way the administrator prompt can fix.
fn needs_admin(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::NotFound)
}

/// Carry out `action` for the editor at `exe`. `Ok` is a message for the
/// notice line, `Err` one for the error banner.
pub fn run(host: &dyn CliToolHost, action: CliToolAction, exe: &Path) -> Result<String, String> {
    let Some(cli) = bundled_cli(exe) else {
        return Ok(NOT_BUNDLED.into());
    };
    if action == CliToolAction::Install && is_transient(&cli) {
        return Err(MOVE_FIRST.into());
    }
    match action {
        CliToolAction::Install => install(host, &cli),
        CliToolAction::Uninstall => uninstall(host, &cli),
    }
}

fn install(host: &dyn CliToolHost, cli: &Path) -> Result<String, String> {
    let link = Path::new(LINK);
    if !host.is_file(cli) {
        return Err(format!(
            "The command-line tool is missing from the app bundle ({}). Download OpenFLUME again.",
            cli.display()
        ));
    }
    let done = format!(
        "Installed the openflume command: {LINK} links to {}. Open a new terminal and run openflume --version.",
        cli.display()
    );
    let existing = match host.link_state(link) {
        LinkState::Symlink(target) if target == cli => {
            return Ok(format!(
                "The openflume command is already installed: {LINK} links to {}.",
                cli.display()
            ));
        }
        LinkState::Other => {
            return Err(format!(
                "{LINK} exists and is not a link. Remove it, then install the command-line tool again."
            ));
        }
        state => state,
    };
    let direct = match existing {
        LinkState::Symlink(_) => host.remove_link(link),
        _ => Ok(()),
    }
    .and_then(|()| host.symlink(cli, link));
    match direct {
        Ok(()) => Ok(done),
        Err(e) if needs_admin(&e) => {
            let dir = link.parent().unwrap_or(link);
            let command = format!(
                "mkdir -p {} && ln -sf {} {}",
                sh_quote(dir),
                sh_quote(cli),
                sh_quote(link)
            );
            match host.run_as_admin(&command) {
                Ok(()) => Ok(done),
                Err(AdminError::Canceled) => {
                    Ok("Canceled. The openflume command was not installed.".into())
                }
                Err(AdminError::Failed(why)) => {
                    Err(format!("Failed to install the openflume command: {why}"))
                }
            }
        }
        Err(e) => Err(format!("Failed to install the openflume command: {e}")),
    }
}

fn uninstall(host: &dyn CliToolHost, cli: &Path) -> Result<String, String> {
    let link = Path::new(LINK);
    match host.link_state(link) {
        LinkState::Missing => Ok(format!(
            "The openflume command is not installed: there is nothing at {LINK}."
        )),
        LinkState::Other => Err(format!(
            "{LINK} is not a link to OpenFLUME.app and was left in place."
        )),
        LinkState::Symlink(target) if target != cli && !is_bundle_cli(&target) => Err(format!(
            "{LINK} links to {}, not to OpenFLUME.app, and was left in place.",
            target.display()
        )),
        LinkState::Symlink(_) => {
            let done = format!("Removed the openflume command ({LINK}).");
            match host.remove_link(link) {
                Ok(()) => Ok(done),
                Err(e) if needs_admin(&e) => {
                    match host.run_as_admin(&format!("rm -f {}", sh_quote(link))) {
                        Ok(()) => Ok(done),
                        Err(AdminError::Canceled) => {
                            Ok("Canceled. The openflume command was left in place.".into())
                        }
                        Err(AdminError::Failed(why)) => {
                            Err(format!("Failed to remove the openflume command: {why}"))
                        }
                    }
                }
                Err(e) => Err(format!("Failed to remove the openflume command: {e}")),
            }
        }
    }
}
