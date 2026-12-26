//! System tray icon, shown while "Close to tray" is on.
//!
//! The icon is created on the UI thread, so the app creates and drops it from `logic`.
//! Clicks arrive on that thread's loop; they are queued here and the UI is woken to handle
//! them. The menu shows the video and has play/pause. Only on a Mac: elsewhere there's none.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// A left click on the icon: shows or hides the window, or plays/pauses if the setting says
    /// so. A double-click is two of these.
    Click,
    /// The menu's "Show"/"Hide" item: whichever it says.
    Toggle,
    PlayPause,
    Quit,
}

static PENDING: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
static INTERACTING: AtomicBool = AtomicBool::new(false);

/// How soon a second click makes a double-click: macOS's default.
pub fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(500)
}

const ICON_SIZE: u32 = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Now {
    /// "Title — Channel", or None when nothing's playing.
    video: Option<String>,
    playing: bool,
}

pub struct Tray {
    #[cfg(target_os = "macos")]
    icon: desktop::Icon,
    /// What the "Show"/"Hide" item says now: true for "Hide".
    shown: bool,
    /// The video the menu and tooltip show now, and whether it says "Pause".
    now: Now,
}

impl Tray {
    /// `wake` is called (from the UI thread's message loop) after each click.
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    pub fn new(icon: &crate::appicon::Variant, wake: impl Fn() + Send + Sync + Clone + 'static) -> anyhow::Result<Self> {
        #[cfg(not(target_os = "macos"))]
        anyhow::bail!("only on a Mac");
        #[cfg(target_os = "macos")]
        {
            let png = icon.rgba(ICON_SIZE).ok_or_else(|| anyhow::anyhow!("icon doesn't decode"))?;
            Ok(Self { icon: desktop::build(png, wake)?, shown: false, now: Now::default() })
        }
    }

    /// Say "Hide Damru" while the window is on screen, else "Show Damru".
    pub fn set_shown(&mut self, shown: bool) {
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        #[cfg(target_os = "macos")]
        self.icon.set_shown(shown);
    }

    /// The video (title and channel) in the menu and the tooltip, and "Pause" while it plays.
    pub fn set_now(&mut self, video: Option<(&str, &str)>, playing: bool) {
        let video = video.map(|(title, channel)| if channel.is_empty() { title.to_owned() } else { format!("{title} — {channel}") });
        let now = Now { video, playing };
        if now == self.now {
            return;
        }
        self.now = now;
        #[cfg(target_os = "macos")]
        self.icon.set_now(&self.now);
    }
}

/// The app's name, with the video under it.
fn tooltip(video: Option<&str>) -> String {
    let Some(video) = video else { return crate::NAME.to_owned() };
    format!("{}\n{}", crate::NAME, cut(video, 120))
}

/// The video's line at the top of the menu. The menu is as wide as its widest item, so a
/// long title would stretch it across the screen; past 60 letters it ends in "…".
fn menu_line(video: &str) -> String {
    cut(video, 60)
}

/// `s`, or as much of it as fits in `max` letters with a "…" after. It's cut between letters
/// as a reader sees them (an accent or an emoji made of several characters stays whole).
fn cut(s: &str, max: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    if s.graphemes(true).count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.graphemes(true).take(max - 1).collect();
    // No space before the "…".
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// Add a small, opaque play/pause badge without changing the selected app icon underneath it.
fn state_badge(mut image: image::RgbaImage, playing: bool) -> image::RgbaImage {
    let side = image.width().min(image.height());
    if side < 8 {
        return image;
    }
    let cx = image.width() as f32 * 0.76;
    let cy = image.height() as f32 * 0.76;
    let radius = side as f32 * 0.235;
    let blend = |dst: &mut image::Rgba<u8>, src: [u8; 4]| {
        let sa = src[3] as f32 / 255.0;
        let da = dst[3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a == 0.0 {
            *dst = image::Rgba([0, 0, 0, 0]);
            return;
        }
        for i in 0..3 {
            dst[i] = (((src[i] as f32 * sa) + (dst[i] as f32 * da * (1.0 - sa))) / out_a).round() as u8;
        }
        dst[3] = (out_a * 255.0).round() as u8;
    };
    for y in 0..image.height() {
        for x in 0..image.width() {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= radius * radius {
                blend(image.get_pixel_mut(x, y), [20, 20, 20, 235]);
            }
        }
    }
    // Kept well inside the disc, so a dark ring shows around the glyph.
    let half_h = side as f32 * 0.14;
    let top = (cy - half_h).round().max(0.0) as u32;
    let bottom = (cy + half_h).round().min(image.height() as f32) as u32;
    if playing {
        // Whole pixels, so both bars come out the same width at every size.
        let bar = (side as f32 * 0.09).round().max(1.0) as u32;
        let gap = (side as f32 * 0.105).round().max(1.0) as u32;
        let left = (cx - (2 * bar + gap) as f32 / 2.0).round().max(0.0) as u32;
        for bar_left in [left, left + bar + gap] {
            for y in top..bottom {
                for x in bar_left..(bar_left + bar).min(image.width()) {
                    blend(image.get_pixel_mut(x, y), [255, 255, 255, 255]);
                }
            }
        }
    } else {
        // Sits a little right of centre, where a play triangle looks centred.
        let left = (cx - side as f32 * 0.09).round().max(0.0) as u32;
        let length = side as f32 * 0.27;
        let mid = (top + bottom) as f32 / 2.0;
        let half = (bottom - top) as f32 / 2.0;
        for y in top..bottom {
            let fy = (y as f32 + 0.5 - mid).abs();
            let to = left + (length * (1.0 - fy / half)).round() as u32;
            for x in left..to.min(image.width()) {
                blend(image.get_pixel_mut(x, y), [255, 255, 255, 255]);
            }
        }
    }
    image
}

fn tray_image(image: image::RgbaImage, now: &Now) -> image::RgbaImage {
    if now.video.is_some() {
        state_badge(image, now.playing)
    } else {
        image
    }
}

fn push(cmd: Cmd, wake: &impl Fn()) {
    INTERACTING.store(true, Ordering::Relaxed);
    PENDING.lock().unwrap().push(cmd);
    wake();
}

fn interact(wake: &impl Fn()) {
    INTERACTING.store(true, Ordering::Relaxed);
    wake();
}

/// Clicks since the last call.
pub fn take() -> Vec<Cmd> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

/// The UI may be losing focus because a tray icon or menu is being used.
pub fn interacting() -> bool {
    INTERACTING.load(Ordering::Relaxed)
}

/// The frame that saw the tray interaction has now handled focus and tray commands.
pub fn finish_interaction() {
    INTERACTING.store(false, Ordering::Relaxed);
}

#[cfg(target_os = "macos")]
mod desktop {
    use std::sync::Once;

    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use super::{Cmd, Now, interact, menu_line, push, tooltip, tray_image};

    /// The icon and the menu items that change.
    pub struct Icon {
        icon: TrayIcon,
        png: image::RgbaImage,
        video: MenuItem,
        play: MenuItem,
        toggle: MenuItem,
    }

    impl Icon {
        pub fn set_shown(&self, shown: bool) {
            self.toggle.set_text(if shown { crate::tr!("window-tray-hide") } else { crate::tr!("window-tray-show") });
        }

        pub fn set_now(&self, now: &Now) {
            let (w, h) = self.png.dimensions();
            match tray_icon::Icon::from_rgba(tray_image(self.png.clone(), now).into_raw(), w, h) {
                Ok(icon) => {
                    if let Err(e) = self.icon.set_icon(Some(icon)) {
                        log::warn!("tray: couldn't update play/pause badge: {e}");
                    }
                }
                Err(e) => log::warn!("tray: couldn't build play/pause badge: {e}"),
            }
            self.video.set_text(now.video.as_deref().map_or_else(|| crate::tr!("player-nothing-playing").to_owned(), menu_line));
            self.play.set_text(if now.playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") });
            self.play.set_enabled(now.video.is_some());
            let _ = self.icon.set_tooltip(Some(tooltip(now.video.as_deref())));
        }
    }

    pub fn build(png: image::RgbaImage, wake: impl Fn() + Send + Sync + Clone + 'static) -> anyhow::Result<Icon> {
        // The handlers are process-wide and can only be set once.
        static HANDLERS: Once = Once::new();
        HANDLERS.call_once(|| {
            let w = wake.clone();
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                match e {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
                        push(Cmd::Click, &w);
                    }
                    TrayIconEvent::Click { .. } | TrayIconEvent::DoubleClick { .. } => interact(&w),
                    _ => {}
                }
            }));
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| match e.id.as_ref() {
                "play" => push(Cmd::PlayPause, &wake),
                "toggle" => push(Cmd::Toggle, &wake),
                "quit" => push(Cmd::Quit, &wake),
                _ => {}
            }));
        });

        let video = MenuItem::with_id("video", crate::tr!("player-nothing-playing"), false, None);
        let play = MenuItem::with_id("play", crate::tr!("ui-play"), false, None);
        let toggle = MenuItem::with_id("toggle", crate::tr!("window-tray-show"), true, None);
        let menu = Menu::with_items(&[
            &video,
            &play,
            &PredefinedMenuItem::separator(),
            &toggle,
            &MenuItem::with_id("quit", crate::tr!("window-quit"), true, None),
        ])?;
        let (w, h) = png.dimensions();
        let icon = TrayIconBuilder::new()
            .with_icon(tray_icon::Icon::from_rgba(png.clone().into_raw(), w, h)?)
            .with_tooltip(crate::NAME)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        Ok(Icon { icon, png, video, play, toggle })
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_line_stays_narrow() {
        assert_eq!(menu_line("Song — Artist"), "Song — Artist");
        let fits = "a".repeat(60);
        assert_eq!(menu_line(&fits), fits);
        assert_eq!(menu_line(&"a".repeat(200)), format!("{}…", "a".repeat(59)));
        // An emoji made of several characters, and a letter with its accent apart, stay whole.
        let family = "👨‍👩‍👧";
        assert_eq!(menu_line(&family.repeat(100)), format!("{}…", family.repeat(59)));
        let e = "e\u{301}";
        assert_eq!(menu_line(&e.repeat(100)), format!("{}…", e.repeat(59)));
        // No space left hanging before the "…".
        assert_eq!(menu_line(&format!("{} b{}", "a".repeat(58), "c".repeat(50))), format!("{}…", "a".repeat(58)));
    }

    #[test]
    fn state_badge_has_separate_pause_bars_and_a_pointed_play_triangle() {
        let base = image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 120, 80, 255]));
        let paused = state_badge(base.clone(), true);
        let play = state_badge(base, false);
        let white = |image: &image::RgbaImage, x, y| image.get_pixel(x, y).0 == [255, 255, 255, 255];

        // The gap between the bars remains the dark badge at the glyph's centre.
        assert!(!white(&paused, 24, 24));
        assert!(white(&paused, 21, 24));
        assert!(white(&paused, 27, 24));

        // The play glyph keeps a straight left edge and narrows only on the right.
        assert!(white(&play, 21, 20));
        assert!(white(&play, 21, 24));
        assert!(!white(&play, 20, 24));
        assert!(!white(&play, 26, 22));
        assert_eq!(paused.dimensions(), play.dimensions());

        // Both glyphs stay inside the dark disc at the tray's sizes.
        for side in [16, 24, 32] {
            let base = image::RgbaImage::from_pixel(side, side, image::Rgba([0, 120, 80, 255]));
            let (centre, radius) = (side as f32 * 0.76, side as f32 * 0.235);
            for playing in [true, false] {
                let badge = state_badge(base.clone(), playing);
                let mut drawn = 0;
                for (x, y, _) in badge.enumerate_pixels().filter(|(x, y, _)| white(&badge, *x, *y)) {
                    let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
                    assert!(dx * dx + dy * dy <= radius * radius, "{side} px, playing {playing}: ({x}, {y}) is outside the disc");
                    drawn += 1;
                }
                assert!(drawn > 0);
            }
        }
    }

    #[test]
    fn tray_badge_is_hidden_without_a_video() {
        let base = image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 120, 80, 255]));
        assert_eq!(tray_image(base.clone(), &Now::default()), base);
        assert_ne!(tray_image(base, &Now { video: Some("Video".to_owned()), playing: false }), image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 120, 80, 255])));
    }
}
