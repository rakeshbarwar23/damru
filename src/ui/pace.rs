//! Frame pacing: no more frames than what's moving needs.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// When the frame being drawn began.
static BEGAN: Mutex<Option<Instant>> = Mutex::new(None);

/// Something slides or fades: the screen sets the pace until it's there.
static MOVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn set_moving(on: bool) {
    MOVING.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn moving() -> bool {
    MOVING.load(std::sync::atomic::Ordering::Relaxed)
}

/// At the start of each frame.
pub(super) fn frame(ctx: &egui::Context) {
    // A second pass in the same frame is no new frame.
    if ctx.current_pass_index() == 0 {
        *BEGAN.lock().unwrap() = Some(Instant::now());
    }
}

/// Asks for the next frame `gap` after this one began. A delay given to egui counts from
/// the moment it's asked, partway through the frame, so a whole frame's work and the
/// drawing would add to it and miss the screen's refresh.
pub(super) fn repaint_after(ctx: &egui::Context, gap: Duration) {
    let began = BEGAN.lock().unwrap().unwrap_or_else(Instant::now);
    ctx.request_repaint_after(gap.saturating_sub(began.elapsed()));
}

/// How long after one frame the next is due while a video plays, or its view opens or closes.
pub(super) fn playback_gap(high_refresh: bool, still: bool) -> Duration {
    if high_refresh {
        least_gap(true)
    } else if still {
        // Browsing with nothing moving but the progress line and the time: the line
        // moves a few pixels a second, about one a frame at 10 fps.
        Duration::from_millis(100)
    } else {
        // The progress line and the time glide with the extrapolated position
        // (`position_smooth`), which needs a frame to show each step: at 4 fps it stepped.
        // A line a few pixels a second needs no more than the now-playing view's 30.
        Duration::from_millis(33)
    }
}

/// The least time between frames nobody is clicking, typing or scrolling for. With "High
/// refresh rate" the screen sets the pace, through vsync or [`frame`]: waiting for a time of
/// our own as well would miss some of its refreshes. The 1 ms only stops a screen without
/// vsync from drawing as fast as it can; it's less than a refresh on any screen there is.
fn least_gap(high_refresh: bool) -> Duration {
    Duration::from_millis(if high_refresh { 1 } else { 16 })
}

/// How much longer a frame has to wait, `since` the last one. `acting`: the listener is
/// doing something that wants every frame.
pub(super) fn hold(high_refresh: bool, acting: bool, since: Duration) -> Option<Duration> {
    if acting { None } else { least_gap(high_refresh).checked_sub(since) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn off_keeps_the_lower_rates() {
        assert_eq!(playback_gap(false, false), MS(33));
        assert_eq!(playback_gap(false, true), MS(100));
        assert_eq!(hold(false, false, MS(6)), Some(MS(10)));
        assert_eq!(hold(false, false, MS(17)), None);
    }

    /// Frames begin one refresh apart: nothing of ours may ask one to wait past the next.
    #[test]
    fn high_refresh_leaves_the_pace_to_the_screen() {
        for hz in [60.0, 75.0, 120.0, 144.0, 165.0, 240.0, 360.0, 540.0, 750.0] {
            let refresh = Duration::from_secs_f64(1.0 / hz);
            assert_eq!(hold(true, false, refresh), None, "{hz} Hz");
            for still in [false, true] {
                assert!(playback_gap(true, still) < refresh, "{hz} Hz");
            }
        }
    }

    #[test]
    fn high_refresh_without_vsync_is_still_held() {
        assert_eq!(hold(true, false, Duration::ZERO), Some(MS(1)));
        assert_eq!(hold(true, false, Duration::from_micros(400)), Some(Duration::from_micros(600)));
    }

    #[test]
    fn a_click_or_scroll_never_waits() {
        for high_refresh in [false, true] {
            assert_eq!(hold(high_refresh, true, Duration::ZERO), None);
        }
    }

    /// The switch in Settings is the one the pacing goes by.
    #[test]
    fn the_setting_reaches_the_pacing() {
        assert!(include_str!("pages.rs").contains("toggle(ui, &mut app.high_refresh,"));
        let app = include_str!("mod.rs");
        for used in ["pace::playback_gap(self.high_refresh,", "frame_pace(raw, self.high_refresh)", "pace::hold(high_refresh,"] {
            assert!(app.contains(used), "{used}");
        }
    }
}
