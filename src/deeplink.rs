//! Links the app is launched with (`damru https://youtu.be/…`), queued here for the UI,
//! which drains them with `take()` (the same pattern as `tray.rs`).

use std::sync::Mutex;

use crate::link::Link;

static PENDING: Mutex<Vec<Link>> = Mutex::new(Vec::new());

/// The first link among the process arguments.
pub fn from_args() -> Option<Link> {
    std::env::args_os().skip(1).find_map(|a| crate::link::parse(&a.to_string_lossy()))
}

/// Queue a link for the UI.
pub fn push(link: Link) {
    PENDING.lock().unwrap().push(link);
}

/// Links queued since the last call, oldest first.
pub fn take() -> Vec<Link> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}
