//! Opens a file or folder with the app the system has for it.

const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else if cfg!(windows) {
    "explorer"
} else {
    "xdg-open"
};

pub fn path(path: &std::path::Path) {
    if let Err(e) = std::process::Command::new(OPENER).arg(path).spawn() {
        log::warn!("couldn't open {}: {e}", path.display());
    }
}

/// Shows a file in its folder, picked out where the system can.
pub fn show(file: &std::path::Path) {
    let mut cmd = std::process::Command::new(OPENER);
    #[cfg(windows)]
    {
        // Explorer reads its own command line: the quotes go around the path alone.
        std::os::windows::process::CommandExt::raw_arg(&mut cmd, format!("/select,\"{}\"", file.display()));
    }
    #[cfg(not(windows))]
    if cfg!(target_os = "macos") {
        cmd.arg("-R").arg(file);
    } else {
        return path(file.parent().unwrap_or(file));
    }
    if let Err(e) = cmd.spawn() {
        log::warn!("couldn't show {}: {e}", file.display());
    }
}
