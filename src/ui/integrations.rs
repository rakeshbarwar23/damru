//! The system media controls' thumbnail, the app icon, the menu bar's icon and the window's
//! comings and goings.

use std::time::Duration;

use super::{App, dev_var};

impl App {
    /// The window's title, which the Dock and Mission Control show: the video's, or the app's
    /// name with none.
    pub(super) fn sync_title(&mut self, ctx: &egui::Context) {
        let want = window_title(self.current().map(|v| (v.title.as_str(), v.channel.as_str())));
        if want != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(want.clone()));
            self.window_title = want;
        }
    }

    /// Switch the window, Dock and tray to another icon.
    pub(crate) fn set_app_icon(&mut self, ctx: &egui::Context, id: &'static str) {
        if id == self.app_icon {
            return;
        }
        self.app_icon = id;
        let v = crate::appicon::get(id);
        crate::appicon::save(self.backend.data_dir(), id);
        if let Some(icon) = v.icon_data() {
            // winit ignores the window icon on macOS; the Dock takes the application's.
            #[cfg(target_os = "macos")]
            {
                let _ = ctx;
                crate::dock_icon::set(&icon);
            }
            #[cfg(not(target_os = "macos"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon))));
        }
        crate::appicon::sync_bundle(id, self.backend.data_dir());
        // `tray_window` makes it again with the new icon.
        self.tray = None;
        log::info!("app icon: {id}");
    }

    /// Close and start again, e.g. so a new proxy setting takes effect.
    pub(super) fn restart(&mut self, ctx: &egui::Context) {
        self.restart_app = true;
        self.quit(ctx);
    }

    /// Settings › General › Open when you sign in. The system's entry is written again
    /// for every choice but Off, so it starts this copy; how it opens is read at launch.
    pub(super) fn set_autostart(&mut self, start: crate::autostart::Start) {
        use crate::autostart::Start;
        match crate::autostart::set(start != Start::Off) {
            Ok(()) => {
                self.autostart = start;
                self.autostart_error = None;
                // The tray is where it opens: × should keep it there too.
                if start == Start::Tray {
                    self.close_to_tray = true;
                }
            }
            Err(e) => {
                log::warn!("open when signing in: {e:#}");
                self.autostart_error = Some(crate::tr!("settings-autostart-failed", error = format!("{e:#}")));
            }
        }
    }

    /// Close the app for real, even with "Close to tray" on.
    pub(super) fn quit(&mut self, ctx: &egui::Context) {
        self.exiting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// "Close to tray": while it's on there's a tray icon, and × hides the window
    /// behind it. The icon brings the window back or quits. eframe keeps running
    /// `logic` while the window is hidden.
    pub(super) fn tray_window(&mut self, ctx: &egui::Context) {
        // Turning the setting off and on again tries again after a failure.
        self.tray_failed &= self.close_to_tray;
        let want = self.close_to_tray && !self.exiting && !self.tray_failed;
        if want && self.tray.is_none() {
            let c = ctx.clone();
            match crate::tray::Tray::new(crate::appicon::get(self.app_icon), move || c.request_repaint()) {
                Ok(t) => {
                    self.tray = Some(t);
                }
                // Without an icon there'd be no way back: × just closes.
                Err(e) => {
                    log::warn!("tray icon unavailable: {e:#}");
                    self.tray_failed = true;
                }
            }
        } else if !want && self.tray.is_some() {
            self.tray = None;
            if self.in_tray && !self.exiting {
                self.show_window(ctx);
            }
        }
        // A launch at sign-in: into the tray once it's there, else minimized.
        if let Some(start) = self.start_hidden.take() {
            if start == crate::autostart::Start::Tray && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.in_tray = true;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        if self.tray.is_none() {
            return;
        }
        let hide = |app: &mut Self| {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            app.in_tray = true;
        };
        let show = |app: &mut Self| app.show_window(ctx);
        if close_hides(ctx.input(|i| i.viewport().close_requested()), self.exiting, true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide(self);
        }
        // Minimized counts as hidden: "Show" is what brings it back.
        let shown = |app: &Self| !app.in_tray && ctx.input(|i| i.viewport().minimized) != Some(true);
        let toggle_window = |app: &mut Self| {
            if shown(app) { hide(app) } else { show(app) }
        };
        for cmd in crate::tray::take() {
            match cmd {
                crate::tray::Cmd::Click => {
                    if tray_click_toggles(&mut self.tray_toggled, std::time::Instant::now(), crate::tray::double_click_time()) {
                        toggle_window(self);
                    }
                }
                crate::tray::Cmd::Toggle => toggle_window(self),
                // As the media keys do.
                crate::tray::Cmd::PlayPause => self.toggle(),
                crate::tray::Cmd::Quit => self.quit(ctx),
            }
        }
        let shown = shown(self);
        // "Pause" while a video is starting too, as the media controls have it.
        let playing = self.playing() || self.buffering();
        let video = self.current().map(|v| (v.title.clone(), v.channel.clone()));
        if let Some(t) = &mut self.tray {
            t.set_shown(shown);
            t.set_now(video.as_ref().map(|(title, channel)| (title.as_str(), channel.as_str())), playing);
        }
    }

    /// macOS: the red button and ⌘W hide the window and the sound plays on, as Mac apps
    /// do, tray icon or not; the Dock icon brings it back. Settings… and Quit come from the
    /// menu bar (see `crate::macos`). With the tray icon on, `tray_window` hides it already.
    #[cfg(target_os = "macos")]
    pub(super) fn mac_window(&mut self, ctx: &egui::Context) {
        if self.tray.is_none() && !self.exiting && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.in_tray = true;
        }
        for cmd in crate::macos::take() {
            match cmd {
                crate::macos::Cmd::Settings => {
                    // The mini player is this window without its pages: back to the full
                    // window first, or Settings opens where it can't be seen.
                    if self.mini.target() {
                        self.mini.request(false);
                        ctx.request_repaint();
                    }
                    self.show_window(ctx);
                    self.go(super::Page::Settings);
                }
                crate::macos::Cmd::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                crate::macos::Cmd::Reopen => self.show_window(ctx),
                crate::macos::Cmd::Quit => self.quit(ctx),
            }
        }
    }

    /// The system-wide shortcut for the window: in front, it goes to the tray (with the
    /// tray icon on) or the taskbar; hidden, minimized or behind another app, it comes
    /// to the front.
    pub(super) fn toggle_window(&mut self, ctx: &egui::Context) {
        let (focused, minimized) = ctx.input(|i| (i.viewport().focused, i.viewport().minimized));
        if self.in_tray || minimized == Some(true) || focused != Some(true) {
            return self.show_window(ctx);
        }
        if self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.in_tray = true;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Hidden (minimized or in the tray) for a while: give back the memory that only
    /// drawing needs. The pictures' textures and their downloaded copies go, and the blur's
    /// textures shrink. Shown again,
    /// the covers come back from the disk cache. `FLICK_TRIM_AFTER=<secs>` changes the wait.
    pub(super) fn trim_hidden(&mut self, ctx: &egui::Context) {
        if !self.window_hidden {
            self.hidden_since = None;
            self.trim = super::Trim::No;
            return;
        }
        // Not the pass's time: no pass runs for a minimized window, so that one stands still.
        let since = *self.hidden_since.get_or_insert_with(std::time::Instant::now);
        match self.trim {
            super::Trim::No => {
                let after = dev_var("FLICK_TRIM_AFTER").and_then(|v| v.parse().ok()).unwrap_or(TRIM_AFTER);
                let left = after - since.elapsed().as_secs_f64();
                if left > 0.0 {
                    ctx.request_repaint_after(Duration::from_secs_f64(left));
                    return;
                }
                ctx.forget_all_images();
                // Covered, the frame painted for it is what would show when uncovered, until
                // that's noticed: the textures go with the next frame drawn instead.
                if self.occluded {
                    self.trim = super::Trim::Done;
                    return;
                }
                // eframe paints nothing for a minimized window, and the textures would only
                // go with the next painted frame: when it's back.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                ctx.request_repaint();
                self.trim = super::Trim::Paint;
            }
            super::Trim::Paint | super::Trim::Done => {}
        }
    }

    /// Bring the window back (from the tray, or minimized) and to the front.
    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        self.in_tray = false;
        self.focus_mini_switch_at = None;
        if self.focus_mini_active {
            self.focus_mini_active = false;
            self.focus_mini_interacted = false;
            self.mini.request(false);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Download the media controls' thumbnail through our own client, into a file.
    pub(super) fn fetch_media_cover(&self, video_id: String, url: String) {
        let (slot, b) = (self.media_cover.clone(), self.backend.clone());
        let dir = self.backend.data_dir().join("media-cover");
        self.backend.spawn(async move {
            let res = async {
                let bytes = b.http().get(&url).send().await?.error_for_status()?.bytes().await?;
                // A new name per video, so no older one shows from a cache.
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir)?;
                let path = dir.join(format!("{}.jpg", file_safe(&video_id)));
                std::fs::write(&path, &bytes)?;
                anyhow::Ok(path)
            }
            .await;
            match res {
                Ok(path) => {
                    *slot.lock().unwrap() = Some((video_id, format!("file://{}", path.display())));
                    b.wake();
                }
                Err(e) => log::debug!("media cover: {e:#}"),
            }
        });
    }
}

/// How long hidden before memory is given back, seconds.
const TRIM_AFTER: f64 = 30.0;

/// "Title – Channel" for a video, the app's name without one.
fn window_title(video: Option<(&str, &str)>) -> String {
    match video {
        Some((title, channel)) if !title.is_empty() && !channel.is_empty() => format!("{title} – {channel}"),
        Some((title, _)) if !title.is_empty() => title.to_owned(),
        _ => crate::NAME.to_owned(),
    }
}

/// Whether × hides the window instead of closing the app: not without an icon to bring it
/// back with, nor when closing for real.
fn close_hides(requested: bool, exiting: bool, icon: bool) -> bool {
    requested && !exiting && icon
}

/// A song's ID as a file name: only letters, digits, `-` and `_`, so one that isn't a
/// YouTube ID can't point outside the folder.
fn file_safe(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect()
}

/// Whether a tray click at `now` shows or hides the window: not within `wait` (the
/// double-click time) of the `last` one that did, so a double-click does it only once.
fn tray_click_toggles(last: &mut Option<std::time::Instant>, now: std::time::Instant, wait: std::time::Duration) -> bool {
    if last.is_some_and(|at| now.saturating_duration_since(at) <= wait) {
        return false;
    }
    *last = Some(now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tray_double_click_toggles_the_window_once() {
        let (start, wait) = (std::time::Instant::now(), std::time::Duration::from_millis(500));
        let mut last = None;
        let mut click = |ms| tray_click_toggles(&mut last, start + std::time::Duration::from_millis(ms), wait);
        assert!(click(0));
        assert!(!click(300));
        // Counted from the click that toggled, not the ignored one.
        assert!(click(600));
        assert!(!click(700));
    }

    #[test]
    fn window_title_is_the_video() {
        assert_eq!(window_title(Some(("Get Lucky", "Daft Punk"))), "Get Lucky – Daft Punk");
        assert_eq!(window_title(Some(("Get Lucky", ""))), "Get Lucky");
        assert_eq!(window_title(Some(("", ""))), "Damru");
        assert_eq!(window_title(None), "Damru");
    }

    #[test]
    fn closing_hides_only_behind_an_icon() {
        assert!(close_hides(true, false, true));
        assert!(!close_hides(true, false, false));
        assert!(!close_hides(true, true, true));
        assert!(!close_hides(false, false, true));
    }

}
