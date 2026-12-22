//! ArasakaOS: what RustyFiles would hand to explorer.exe (Control Panel applets, `::{CLSID}` and `shell:` places it does not
//! list, disk images) goes to ArasakaOS's rust-explorer, installed beside rustyfiles.exe. Explorer is not running there.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

fn rust_explorer() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|e| e.with_file_name("rust-explorer.exe")).filter(|p| p.is_file())
}

/// rust-explorer is installed beside this exe and stands in for Explorer.
pub fn replaces_explorer() -> bool {
    rust_explorer().is_some()
}

/// rust-explorer beside this exe, else Explorer as upstream does.
pub fn explorer(arg: &str) -> std::io::Result<Child> {
    let ours = rust_explorer();
    Command::new(ours.as_deref().unwrap_or(Path::new("explorer.exe"))).arg(arg).spawn()
}
