//! Embeds the app icon in the Windows executables. Explorer, the taskbar,
//! shortcuts and `.fn` files show the icon resource of the `.exe`; the window
//! icon eframe sets at run time covers only the open window.

fn main() {
    println!("cargo:rerun-if-changed=packaging/icons/icon.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/icons/icon.ico");
        if let Err(e) = res.compile() {
            panic!("embedding the Windows icon failed: {e}");
        }
    }
}
