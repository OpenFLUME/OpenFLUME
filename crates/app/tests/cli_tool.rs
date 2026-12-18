//! **Install command-line tool**: the link decisions of `state::cli_tool`
//! over a mock file system and a mock administrator prompt (osascript is
//! never run). The command exists on macOS and the cases use Unix paths, so
//! they run on Unix only.
#![cfg(unix)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use openflume_app::state::cli_tool::{
    AdminError, CliToolAction, CliToolHost, LINK, LinkState, MOVE_FIRST, NOT_BUNDLED, admin_script,
    bundled_cli, run, sh_quote,
};

const EXE: &str = "/Applications/OpenFLUME.app/Contents/MacOS/openflume-app";
const CLI: &str = "/Applications/OpenFLUME.app/Contents/MacOS/openflume";

#[derive(Debug, Clone, PartialEq)]
enum Entry {
    File,
    Link(PathBuf),
}

/// A file system where `writable` decides whether `/usr/local/bin` may be
/// changed without the prompt, and `admin` is the prompt's answer.
struct Mock {
    fs: RefCell<BTreeMap<PathBuf, Entry>>,
    writable: bool,
    admin: Result<(), AdminError>,
    admin_commands: RefCell<Vec<String>>,
}

impl Mock {
    fn new(writable: bool) -> Self {
        let mut fs = BTreeMap::new();
        fs.insert(PathBuf::from(CLI), Entry::File);
        Mock {
            fs: RefCell::new(fs),
            writable,
            admin: Ok(()),
            admin_commands: RefCell::new(Vec::new()),
        }
    }

    fn with(self, path: &str, entry: Entry) -> Self {
        self.fs.borrow_mut().insert(PathBuf::from(path), entry);
        self
    }

    fn link(&self) -> Option<Entry> {
        self.fs.borrow().get(Path::new(LINK)).cloned()
    }

    fn check_writable(&self) -> std::io::Result<()> {
        if self.writable {
            Ok(())
        } else {
            Err(Error::from(ErrorKind::PermissionDenied))
        }
    }
}

impl CliToolHost for Mock {
    fn link_state(&self, path: &Path) -> LinkState {
        match self.fs.borrow().get(path) {
            None => LinkState::Missing,
            Some(Entry::File) => LinkState::Other,
            Some(Entry::Link(t)) => LinkState::Symlink(t.clone()),
        }
    }

    fn is_file(&self, path: &Path) -> bool {
        self.fs.borrow().get(path) == Some(&Entry::File)
    }

    fn symlink(&self, target: &Path, link: &Path) -> std::io::Result<()> {
        self.check_writable()?;
        let mut fs = self.fs.borrow_mut();
        if fs.contains_key(link) {
            return Err(Error::from(ErrorKind::AlreadyExists));
        }
        fs.insert(link.to_path_buf(), Entry::Link(target.to_path_buf()));
        Ok(())
    }

    fn remove_link(&self, link: &Path) -> std::io::Result<()> {
        self.check_writable()?;
        self.fs
            .borrow_mut()
            .remove(link)
            .map(|_| ())
            .ok_or_else(|| Error::from(ErrorKind::NotFound))
    }

    fn run_as_admin(&self, command: &str) -> Result<(), AdminError> {
        self.admin_commands.borrow_mut().push(command.to_string());
        self.admin.clone()?;
        // What the two command lines the module issues do.
        let mut fs = self.fs.borrow_mut();
        if command.starts_with("rm -f ") {
            fs.remove(Path::new(LINK));
        } else {
            let target = command
                .split(" && ln -sf ")
                .nth(1)
                .and_then(|rest| rest.split("' '").next())
                .map(|t| t.trim_start_matches('\''))
                .expect("an ln command");
            fs.insert(PathBuf::from(LINK), Entry::Link(PathBuf::from(target)));
        }
        Ok(())
    }
}

fn install(host: &Mock) -> Result<String, String> {
    run(host, CliToolAction::Install, Path::new(EXE))
}

fn uninstall(host: &Mock) -> Result<String, String> {
    run(host, CliToolAction::Uninstall, Path::new(EXE))
}

#[test]
fn the_cli_is_found_only_inside_an_app_bundle() {
    assert_eq!(bundled_cli(Path::new(EXE)), Some(PathBuf::from(CLI)));
    assert_eq!(
        bundled_cli(Path::new(
            "/Users/me/Apps/Flume Copy.app/Contents/MacOS/openflume-app"
        )),
        Some(PathBuf::from(
            "/Users/me/Apps/Flume Copy.app/Contents/MacOS/openflume"
        ))
    );
    for exe in [
        "/Users/me/OpenFLUME/target/release/openflume-app",
        "/Applications/OpenFLUME/Contents/MacOS/openflume-app",
        "/Applications/OpenFLUME.app/MacOS/openflume-app",
        "openflume-app",
        "/",
    ] {
        assert_eq!(bundled_cli(Path::new(exe)), None, "{exe}");
    }
}

#[test]
fn outside_a_bundle_both_commands_explain_and_change_nothing() {
    let host = Mock::new(true);
    let exe = Path::new("/Users/me/OpenFLUME/target/release/openflume-app");
    for action in [CliToolAction::Install, CliToolAction::Uninstall] {
        assert_eq!(run(&host, action, exe), Ok(NOT_BUNDLED.to_string()));
    }
    assert_eq!(host.link(), None);
    assert!(host.admin_commands.borrow().is_empty());
}

#[test]
fn a_writable_bin_directory_gets_the_link_without_a_prompt() {
    let host = Mock::new(true);
    let msg = install(&host).expect("installed");
    assert!(msg.starts_with("Installed the openflume command"), "{msg}");
    assert_eq!(host.link(), Some(Entry::Link(CLI.into())));
    assert!(host.admin_commands.borrow().is_empty());
}

#[test]
fn a_protected_bin_directory_goes_through_the_administrator_prompt() {
    let host = Mock::new(false);
    install(&host).expect("installed");
    assert_eq!(host.link(), Some(Entry::Link(CLI.into())));
    assert_eq!(
        host.admin_commands.borrow().as_slice(),
        [format!(
            "mkdir -p '/usr/local/bin' && ln -sf '{CLI}' '/usr/local/bin/openflume'"
        )]
    );
}

#[test]
fn a_canceled_prompt_is_a_notice_and_a_failed_one_an_error() {
    let mut host = Mock::new(false);
    host.admin = Err(AdminError::Canceled);
    assert!(install(&host).is_ok_and(|m| m.starts_with("Canceled")));
    assert_eq!(host.link(), None);

    host.admin = Err(AdminError::Failed("disk full".into()));
    let err = install(&host).expect_err("failed");
    assert!(err.ends_with("disk full"), "{err}");
}

#[test]
fn installing_twice_is_a_no_op() {
    let host = Mock::new(false).with(LINK, Entry::Link(CLI.into()));
    let msg = install(&host).expect("ok");
    assert!(msg.contains("already installed"), "{msg}");
    assert!(host.admin_commands.borrow().is_empty());
}

#[test]
fn a_link_to_a_moved_app_is_replaced() {
    let old = "/Users/me/Downloads/OpenFLUME.app/Contents/MacOS/openflume";
    for writable in [true, false] {
        let host = Mock::new(writable).with(LINK, Entry::Link(old.into()));
        install(&host).expect("installed");
        assert_eq!(
            host.link(),
            Some(Entry::Link(CLI.into())),
            "writable {writable}"
        );
    }
}

#[test]
fn a_file_that_is_not_a_link_is_never_overwritten() {
    let host = Mock::new(true).with(LINK, Entry::File);
    assert!(install(&host).is_err());
    assert!(uninstall(&host).is_err());
    assert_eq!(host.link(), Some(Entry::File));
    assert!(host.admin_commands.borrow().is_empty());
}

#[test]
fn a_bundle_without_its_cli_is_reported() {
    let host = Mock::new(true);
    host.fs.borrow_mut().remove(Path::new(CLI));
    assert!(install(&host).is_err_and(|e| e.contains("missing from the app bundle")));
    assert_eq!(host.link(), None);
}

#[test]
fn the_app_must_leave_the_disk_image_before_installing() {
    let host = Mock::new(true);
    for exe in [
        "/Volumes/OpenFLUME/OpenFLUME.app/Contents/MacOS/openflume-app",
        "/private/var/folders/x/AppTranslocation/1234/d/OpenFLUME.app/Contents/MacOS/openflume-app",
    ] {
        assert_eq!(
            run(&host, CliToolAction::Install, Path::new(exe)),
            Err(MOVE_FIRST.to_string()),
            "{exe}"
        );
    }
    assert_eq!(host.link(), None);
}

#[test]
fn uninstall_removes_a_link_to_any_copy_of_the_app_only() {
    for writable in [true, false] {
        let host = Mock::new(writable).with(LINK, Entry::Link(CLI.into()));
        assert!(uninstall(&host).is_ok_and(|m| m.starts_with("Removed")));
        assert_eq!(host.link(), None, "writable {writable}");
        assert_eq!(host.admin_commands.borrow().len(), usize::from(!writable));
    }
    let moved = "/Users/me/Apps/OpenFLUME.app/Contents/MacOS/openflume";
    let host = Mock::new(true).with(LINK, Entry::Link(moved.into()));
    uninstall(&host).expect("removed");
    assert_eq!(host.link(), None);

    let brew = "/usr/local/Cellar/openflume/0.5.0/bin/openflume";
    let host = Mock::new(true).with(LINK, Entry::Link(brew.into()));
    assert!(uninstall(&host).is_err());
    assert_eq!(host.link(), Some(Entry::Link(brew.into())));
}

#[test]
fn uninstall_without_a_link_says_so() {
    let host = Mock::new(false);
    assert!(uninstall(&host).is_ok_and(|m| m.contains("not installed")));
    assert!(host.admin_commands.borrow().is_empty());
}

#[test]
fn paths_are_quoted_for_the_shell_and_for_applescript() {
    let odd = Path::new("/Users/o'neil/My \"Apps\"/OpenFLUME.app");
    assert_eq!(
        sh_quote(odd),
        r#"'/Users/o'\''neil/My "Apps"/OpenFLUME.app'"#
    );
    let script = admin_script(&format!("ln -sf {} x", sh_quote(odd)));
    assert_eq!(
        script,
        r#"do shell script "ln -sf '/Users/o'\\''neil/My \"Apps\"/OpenFLUME.app' x" with administrator privileges"#
    );
}
