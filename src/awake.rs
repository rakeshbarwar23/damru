//! Keeps the computer awake while something plays: no sleep, and no screen blanking or lock
//! either while the video is on show, or for any with Settings › Playback › Keep the screen
//! on. A worker thread holds the request. On a Mac and Windows.

use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

/// How awake to keep the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Keep {
    Nothing,
    /// No sleep: a video heard, not seen.
    System,
    /// No sleep, and the screen stays on and unlocked: a video on show, or any
    /// with `screen_on`.
    Display,
}

impl Keep {
    pub fn of(playing: bool, video: bool, screen_on: bool) -> Self {
        match (playing, video || screen_on) {
            (false, _) => Self::Nothing,
            (true, false) => Self::System,
            (true, true) => Self::Display,
        }
    }
}

/// How long a step down waits before it's taken: between videos, or for a seek, the
/// player stops only for a moment.
const GRACE: Duration = Duration::from_secs(3);

/// What playing reads as in the OS's list of what keeps it awake. Looked up when a hold
/// is taken, which the window's frames ask for, so once the language is picked.
#[cfg(target_os = "macos")]
fn reason() -> &'static str {
    crate::tr!("status-keeping-awake")
}

pub struct Awake {
    tx: Sender<Keep>,
    sent: Keep,
}

impl Awake {
    pub fn spawn() -> Option<Self> {
        let (tx, rx) = crossbeam_channel::unbounded();
        std::thread::Builder::new()
            .name("awake".into())
            .spawn(move || {
                // A unit struct only on some systems.
                #[allow(clippy::default_constructed_unit_structs)]
                let mut hold = os::Hold::default();
                run(&rx, GRACE, |keep| hold.set(keep));
            })
            .ok()?;
        Some(Self { tx, sent: Keep::Nothing })
    }

    /// Called every frame; only changes go to the worker.
    pub fn set(&mut self, keep: Keep) {
        if keep != self.sent {
            self.sent = keep;
            let _ = self.tx.send(keep);
        }
    }
}

/// Takes each wanted level as it comes, a step down only once it has lasted `grace`.
/// Ends when the app does, which lets go of whatever is held.
fn run(rx: &Receiver<Keep>, grace: Duration, mut apply: impl FnMut(Keep)) {
    let mut held = Keep::Nothing;
    while let Ok(mut want) = rx.recv() {
        while want < held {
            match rx.recv_timeout(grace) {
                Ok(k) => want = k,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if want != held {
            log::debug!("keep awake: {want:?}");
            apply(want);
            held = want;
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::{CStr, c_char, c_void};

    use super::{Keep, reason};

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100;
    const ASSERTION_ON: u32 = 255;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    /// The power assertion held, if any.
    #[derive(Default)]
    pub struct Hold(Option<u32>);

    impl Hold {
        pub fn set(&mut self, keep: Keep) {
            let new = match keep {
                Keep::Nothing => None,
                Keep::System => assert(c"PreventUserIdleSystemSleep"),
                Keep::Display => assert(c"PreventUserIdleDisplaySleep"),
            };
            if let Some(id) = std::mem::replace(&mut self.0, new) {
                unsafe { IOPMAssertionRelease(id) };
            }
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            self.set(Keep::Nothing);
        }
    }

    fn assert(kind: &CStr) -> Option<u32> {
        let reason = std::ffi::CString::new(reason()).ok()?;
        unsafe {
            let kind = CFStringCreateWithCString(std::ptr::null(), kind.as_ptr(), UTF8);
            let name = CFStringCreateWithCString(std::ptr::null(), reason.as_ptr(), UTF8);
            let mut id = 0;
            let ok = !kind.is_null() && !name.is_null() && IOPMAssertionCreateWithName(kind, ASSERTION_ON, name, &mut id) == 0;
            for s in [kind, name].into_iter().filter(|s| !s.is_null()) {
                CFRelease(s);
            }
            if !ok {
                log::warn!("keep awake: IOPMAssertionCreateWithName failed");
            }
            ok.then_some(id)
        }
    }
}

#[cfg(windows)]
mod os {
    use super::Keep;
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

    #[derive(Default)]
    pub struct Hold;

    impl Hold {
        /// It lasts as long as the thread that asks, which is always this one.
        pub fn set(&mut self, keep: Keep) {
            let how = match keep {
                Keep::Nothing => ES_CONTINUOUS,
                Keep::System => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
                Keep::Display => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            };
            // SAFETY: only takes a number.
            unsafe { SetThreadExecutionState(how) };
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use super::Keep;

    #[derive(Default)]
    pub struct Hold;

    impl Hold {
        pub fn set(&mut self, _: Keep) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Waits well inside or well past the grace, so a slow or busy runner (macOS's
    // sleeps can overshoot by tens of milliseconds) doesn't change the outcome.
    const GRACE_MS: u64 = 200;
    const SHORT: u64 = 10;
    const LONG: u64 = 600;

    fn applied(sends: &[(Keep, u64)]) -> Vec<Keep> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let sends = sends.to_vec();
        let sender = std::thread::spawn(move || {
            for (k, wait) in sends {
                std::thread::sleep(Duration::from_millis(wait));
                tx.send(k).unwrap();
            }
            // Long enough for the last step down to be taken, then the app quits.
            std::thread::sleep(Duration::from_millis(LONG));
        });
        let mut got = vec![];
        run(&rx, Duration::from_millis(GRACE_MS), |k| got.push(k));
        sender.join().unwrap();
        got
    }

    #[test]
    fn playing_and_videos_keep_it_awake() {
        assert_eq!(Keep::of(false, true, false), Keep::Nothing);
        assert_eq!(Keep::of(true, false, false), Keep::System);
        assert_eq!(Keep::of(true, true, false), Keep::Display);
        // Keep the screen on: a video keeps it on too, and nothing when paused.
        assert_eq!(Keep::of(true, false, true), Keep::Display);
        assert_eq!(Keep::of(true, true, true), Keep::Display);
        assert_eq!(Keep::of(false, false, true), Keep::Nothing);
        assert_eq!(Keep::of(false, true, true), Keep::Nothing);
    }

    #[test]
    fn a_step_up_is_taken_at_once_and_a_step_down_once_it_lasts() {
        use Keep::*;
        assert_eq!(applied(&[(System, 0), (Display, 0), (System, LONG), (Nothing, LONG)]), [System, Display, System, Nothing]);
        // Between videos: the pause is over before the grace is.
        assert_eq!(applied(&[(System, 0), (Nothing, SHORT), (System, SHORT)]), [System]);
        // A video closed and opened again just as quickly.
        assert_eq!(applied(&[(Display, 0), (System, SHORT), (Display, SHORT), (Nothing, SHORT)]), [Display, Nothing]);
    }
}
