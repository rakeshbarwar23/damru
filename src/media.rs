
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};

/// How far a seek from the OS without an amount of its own goes (fast forward and rewind).
const SEEK_STEP: Duration = Duration::from_secs(10);

/// How far the position may wander while playing from where the OS has it before it's
/// sent again.
const DRIFT: Duration = Duration::from_secs(1);

pub struct Media {
    /// None while Settings › Window › Media controls is off, or where the OS has none.
    controls: Option<MediaControls>,
    tx: Sender<MediaControlEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// What was last sent, so the per-frame sync only reports changes.
    sent: Option<Sent>,
    /// New metadata went out, which the position has to follow.
    resend: bool,
    /// The video the OS was last told about.
    video: Option<Shown>,
}

/// The window Windows' media controls belong to.
#[cfg(windows)]
static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[cfg(windows)]
pub fn set_window(hwnd: isize) {
    WINDOW.store(hwnd, std::sync::atomic::Ordering::Relaxed);
}

impl Media {
    /// The OS's media controls wait for `set_enabled`.
    pub fn new(tx: Sender<MediaControlEvent>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { controls: None, tx, wake: Arc::new(wake), sent: None, resend: false, video: None }
    }

    /// Settings › Window › Media controls. Off takes the app out of the OS's media controls
    /// and the keyboard's play and pause keys stop reaching it. On puts it back with what's playing.
    pub fn set_enabled(&mut self, on: bool) {
        if on == self.controls.is_some() {
            return;
        }
        if let Some(mut controls) = self.controls.take() {
            let _ = controls.set_playback(MediaPlayback::Stopped);
            if let Err(e) = controls.detach() {
                log::warn!("media controls detach failed: {e:?}");
            }
            return;
        }
        self.controls = self.attach();
        // Everything goes out again on the next sync.
        self.sent = None;
        self.show();
    }

    fn attach(&self) -> Option<MediaControls> {
        #[cfg(windows)]
        let hwnd = Some(WINDOW.load(std::sync::atomic::Ordering::Relaxed) as *mut std::ffi::c_void).filter(|h| !h.is_null());
        // Without one the controls panic.
        #[cfg(windows)]
        hwnd?;
        #[cfg(not(windows))]
        let hwnd = None;
        let config = PlatformConfig { display_name: crate::NAME, dbus_name: "flick", desktop_entry: Some("flick"), hwnd };
        let mut controls = MediaControls::new(config).map_err(|e| log::warn!("media controls unavailable: {e:?}")).ok()?;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        controls
            .attach(move |ev| {
                let _ = tx.send(ev);
                wake();
            })
            .map_err(|e| log::warn!("media controls attach failed: {e:?}"))
            .ok()?;
        Some(controls)
    }

    pub fn set_video(&mut self, title: &str, channel: &str, secs: Option<u32>) {
        self.video = Some(Shown { title: title.into(), channel: channel.into(), cover: None, len: secs.map(|s| Duration::from_secs(s.into())) });
        self.show();
    }

    /// The video's thumbnail as a local file, once downloaded.
    pub fn set_cover(&mut self, file: &str) {
        if let Some(v) = &mut self.video {
            v.cover = Some(file.into());
            self.show();
        }
    }

    fn show(&mut self) {
        if let Some(v) = &self.video
            && let Some(controls) = &mut self.controls
        {
            let _ = controls.set_metadata(MediaMetadata { title: Some(&v.title), artist: Some(&v.channel), album: None, cover_url: v.cover.as_deref(), duration: v.len });
        }
        // macOS drops the position it had before: send it again.
        self.resend = true;
    }

    /// A video starts playing at `at`.
    pub fn start(&mut self, at: Duration) {
        self.send(true, at, Instant::now());
    }

    /// Called every frame with the player's state, so pausing or seeking from anywhere (a
    /// headset, the video ending) reaches the OS. The OS moves the position on by itself while playing, so it's
    /// only sent again when that goes wrong. `loading`: a video is starting, and the
    /// player's position is still the last one's.
    pub fn sync(&mut self, playing: bool, loading: bool, pos: Duration) {
        let now = Instant::now();
        // MPRIS widgets count on from the last position by themselves, so a jump goes out
        // with `Seeked`.
        #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
        let jumped = jumped(self.sent.as_ref(), loading, pos, now);
        if let Some(pos) = due(self.sent.as_ref(), self.resend, playing, loading, pos, now) {
            self.send(playing, pos, now);
            #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
            if jumped && let Some(controls) = &mut self.controls {
                let _ = controls.seeked(pos);
            }
        }
    }

    fn send(&mut self, playing: bool, pos: Duration, now: Instant) {
        self.resend = false;
        self.sent = Some(Sent { playing, pos, at: now });
        let progress = Some(MediaPosition(pos));
        if let Some(controls) = &mut self.controls {
            let _ = controls.set_playback(if playing { MediaPlayback::Playing { progress } } else { MediaPlayback::Paused { progress } });
        }
    }
}

/// The video as the OS was told it.
struct Shown {
    title: String,
    channel: String,
    cover: Option<String>,
    len: Option<Duration>,
}

/// What the OS was told: playing or paused, at `pos`, at `at`.
struct Sent {
    playing: bool,
    pos: Duration,
    at: Instant,
}

impl Sent {
    /// Where the OS has the position by `now`: it counts on while playing.
    fn shown(&self, now: Instant) -> Duration {
        if self.playing { self.pos + now.saturating_duration_since(self.at) } else { self.pos }
    }
}

/// The position to send, if the OS needs telling. `resend`: new metadata went out.
fn due(sent: Option<&Sent>, resend: bool, playing: bool, loading: bool, pos: Duration, now: Instant) -> Option<Duration> {
    // Until the video plays, the OS keeps the position `start` gave it.
    let pos = match sent {
        Some(s) if loading => s.shown(now),
        _ => pos,
    };
    (resend || stale(sent, playing, pos, now)).then_some(pos)
}

/// Whether the OS needs telling: nothing sent yet, play or pause, or a position away
/// from where the OS has it by now (a seek, a stall). Paused, any move is a seek.
fn stale(sent: Option<&Sent>, playing: bool, pos: Duration, now: Instant) -> bool {
    sent.is_none_or(|s| {
        let slack = if s.playing { DRIFT } else { Duration::ZERO };
        s.playing != playing || pos.abs_diff(s.shown(now)) > slack
    })
}

/// Whether `pos` is away from where the video would be by now (a seek, a skip, a stall, a
/// song slow to start), not the video going on: what MPRIS's `Seeked` is for. Not while
/// a video is loading, when the player's position is still the last one's.
#[cfg(any(test, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
fn jumped(sent: Option<&Sent>, loading: bool, pos: Duration, now: Instant) -> bool {
    !loading && sent.is_some_and(|s| pos.abs_diff(s.shown(now)) > DRIFT)
}

/// Where a seek from the OS lands: at a position, or by an amount from `pos`, kept
/// within the video's `len`. `None` for other events.
pub fn seek_target(ev: &MediaControlEvent, pos: Duration, len: Duration) -> Option<Duration> {
    let by = |dir, step| match dir {
        SeekDirection::Forward => pos.saturating_add(step),
        SeekDirection::Backward => pos.saturating_sub(step),
    };
    let to = match *ev {
        MediaControlEvent::SetPosition(MediaPosition(at)) => at,
        MediaControlEvent::Seek(dir) => by(dir, SEEK_STEP),
        MediaControlEvent::SeekBy(dir, step) => by(dir, step),
        _ => return None,
    };
    Some(to.min(len))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn seeks_land_within_the_video() {
        let to = |ev, pos| seek_target(&ev, s(pos), s(200));
        assert_eq!(to(MediaControlEvent::SetPosition(MediaPosition(s(42))), 100), Some(s(42)));
        assert_eq!(to(MediaControlEvent::SetPosition(MediaPosition(s(500))), 100), Some(s(200)));
        assert_eq!(to(MediaControlEvent::Seek(SeekDirection::Forward), 100), Some(s(110)));
        assert_eq!(to(MediaControlEvent::Seek(SeekDirection::Backward), 5), Some(s(0)));
        assert_eq!(to(MediaControlEvent::SeekBy(SeekDirection::Forward, s(30)), 195), Some(s(200)));
        assert_eq!(to(MediaControlEvent::SeekBy(SeekDirection::Backward, s(30)), 100), Some(s(70)));
        assert_eq!(to(MediaControlEvent::Next, 100), None);
    }

    #[test]
    fn a_loading_video_keeps_its_start_and_new_metadata_resends() {
        let t = Instant::now();
        let started = Sent { playing: true, pos: s(0), at: t };
        // Loading, the player still has the last video's 3:00: the OS keeps the start.
        assert_eq!(due(Some(&started), false, true, true, s(180), t + s(2)), None);
        // New metadata mid-load: the start point again, not the last video's position.
        assert_eq!(due(Some(&started), true, true, true, s(180), t + s(2)), Some(s(2)));
        // Playing, it goes by the player.
        assert_eq!(due(Some(&started), true, true, false, s(1), t + s(2)), Some(s(1)));
        assert_eq!(due(None, false, false, false, s(30), t), Some(s(30)));
    }

    #[test]
    fn position_is_sent_only_when_the_os_has_it_wrong() {
        let t = Instant::now();
        let playing = Sent { playing: true, pos: s(10), at: t };
        let paused = Sent { playing: false, pos: s(10), at: t };
        assert!(stale(None, true, s(0), t));
        // Playing on as the OS expects, or near enough.
        assert!(!stale(Some(&playing), true, s(15), t + s(5)));
        assert!(!stale(Some(&playing), true, Duration::from_millis(14_500), t + s(5)));
        // A seek, or a stall the OS kept counting through.
        assert!(stale(Some(&playing), true, s(60), t + s(5)));
        assert!(stale(Some(&playing), true, s(10), t + s(5)));
        // Paused stays put until it's moved, however little.
        assert!(!stale(Some(&paused), false, s(10), t + s(60)));
        assert!(stale(Some(&paused), false, s(30), t + s(60)));
        assert!(stale(Some(&paused), false, s(11), t));
        assert!(stale(Some(&paused), false, Duration::from_millis(9_500), t));
        // Play and pause always go.
        assert!(stale(Some(&paused), true, s(10), t));
        assert!(stale(Some(&playing), false, s(10), t));
    }

    #[test]
    fn only_a_jump_in_the_position_is_seeked() {
        let t = Instant::now();
        let playing = Sent { playing: true, pos: s(10), at: t };
        let paused = Sent { playing: false, pos: s(10), at: t };
        // The song going on, or near enough, and play or pause where it was.
        assert!(!jumped(Some(&playing), false, s(15), t + s(5)));
        assert!(!jumped(Some(&playing), false, Duration::from_millis(15_500), t + s(5)));
        assert!(!jumped(Some(&paused), false, s(10), t + s(60)));
        assert!(!jumped(Some(&playing), false, s(12), t + s(2)));
        // A seek either way, short ones too, a stall, a seek while paused.
        assert!(jumped(Some(&playing), false, s(13), t + s(1)));
        assert!(jumped(Some(&playing), false, s(5), t + s(1)));
        assert!(jumped(Some(&playing), false, s(10), t + s(5)));
        assert!(jumped(Some(&paused), false, s(30), t + s(60)));
        // Not while a video loads, nor before anything was sent.
        assert!(!jumped(Some(&playing), true, s(0), t + s(1)));
        assert!(!jumped(None, false, s(30), t));
    }
}
