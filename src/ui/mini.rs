//! The mini player: the same window, shrunk to the video alone, kept above other windows
//! unless unpinned. Its buttons and seek line come out while it's pointed at. Ctrl+M, I or the
//! picture's button switches; the expand button (or a double-click) switches back.
//!
//! Each mode keeps its own place: the full window goes back to exactly where it was
//! (maximized again if it was), and the strip reopens where it was last moved. Places
//! are kept in physical pixels with the monitor's scale, so they survive moving between
//! monitors with different scaling. Launching always opens the full window: closed in
//! the mini player, the app saves the full window's place for next time.
//!
//! The strip has its own close button on macOS and wherever the app draws the title bar.
//! With a system frame, the strip uses the system's close button.
//! Keeping on top is up to the window manager (Wayland has no way to ask).

mod swipe;

use std::time::Duration;

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2, ViewportCommand, WindowLevel, pos2, vec2};
use serde::{Deserialize, Serialize};

use super::widgets::{self, icon_at, named, text_at};
use super::{Action, App, titlebar};
use crate::theme::{self, icon};

// Decisions that are easy to change.

/// The strip when first opened. It has the picture's shape; the width goes from `MIN_W` to
/// `MAX_W`.
pub const SIZE: Vec2 = vec2(400.0, 225.0);
const MIN_W: f32 = 240.0;
const MAX_W: f32 = 960.0;

/// How tall it is for its width.
fn height(w: f32) -> f32 {
    (w * 9.0 / 16.0).round()
}

/// Kept above other windows until unpinned.
const PINNED_BY_DEFAULT: bool = true;
/// What the strip's × does.
const CLOSE: CloseButton = CloseButton::LikeFullWindow;
/// From the work area's corner, the first time.
const MARGIN: f32 = 16.0;
/// Where its place is saved.
const PLACE_KEY: &str = "mini_window";

/// Keep the window above others or not.
fn set_level(ctx: &egui::Context, on_top: bool) {
    ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }));
}


#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
enum CloseButton {
    /// What the full window's × does: quit, or hide to the tray with "Close to tray".
    LikeFullWindow,
    /// Back to the full window (the expand button's job too).
    Expand,
}

/// Where a window was: its outer corner in physical pixels, its inner size in points,
/// and the monitor's scale and the app's zoom then (points are that big).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    #[serde(default = "unzoomed")]
    pub zoom: f32,
}

fn unzoomed() -> f32 {
    1.0
}

impl Place {
    /// The window's place now, once the platform has said. Wayland never tells apps
    /// where their windows are (nor lets them move them): there only the size counts.
    fn current(ctx: &egui::Context) -> Option<Place> {
        let ppp = ctx.pixels_per_point();
        let size = ctx.content_rect().size();
        let zoom = ctx.zoom_factor();
        ctx.input(|i| {
            let vp = i.viewport();
            let pos = vp.outer_rect.map_or(Pos2::ZERO, |r| r.min * ppp);
            Some(Place { x: pos.x, y: pos.y, w: size.x, h: size.y, scale: vp.native_pixels_per_point?, zoom })
        })
    }

    fn size(&self) -> Vec2 {
        vec2(self.w, self.h)
    }

    /// Its size in points at the app's zoom now (it may have changed since).
    fn size_at(&self, zoom: f32) -> Vec2 {
        self.size() * (self.zoom / zoom)
    }

    /// The outer rectangle in physical pixels, given the frame around the inside (points).
    fn rect_px(&self, frame: Vec2) -> Rect {
        Rect::from_min_size(pos2(self.x, self.y), (self.size() + frame) * self.scale * self.zoom)
    }

    /// eframe's saved-window format, so a launch after closing in the mini player opens
    /// the full window where it was.
    fn eframe_window(&self, maximized: bool) -> String {
        format!(
            "(normal_geometry:(outer_position_pixels:Some((x:{:?},y:{:?})),scale_factor:{:?},inner_size_points:(x:{:?},y:{:?})),fullscreen:false,maximized:{maximized})",
            self.x, self.y, self.scale, self.w, self.h
        )
    }
}

/// The strip's first place: the bottom right of `area` (physical pixels), clear of its
/// edges, for a window with `frame` (points) around its inside. A point is `scale`
/// times `zoom` pixels.
fn corner_place(area: Rect, frame: Vec2, scale: f32, zoom: f32) -> Place {
    let size = SIZE;
    let outer = (size + frame) * scale * zoom;
    let p = area.max - outer - Vec2::splat(MARGIN * scale);
    let p = p.max(area.min);
    Place { x: p.x.round(), y: p.y.round(), w: size.x, h: size.y, scale, zoom }
}

/// A window `size` (points) in the middle of `area` (physical pixels), kept inside it.
fn centered(area: Rect, size: Vec2, frame: Vec2, scale: f32, zoom: f32) -> Place {
    let outer = (size + frame) * scale * zoom;
    let p = (area.center() - outer / 2.0).max(area.min);
    Place { x: p.x.round(), y: p.y.round(), w: size.x, h: size.y, scale, zoom }
}

/// Below the full window's minimum size (points), with a little slack for rounding.
fn too_small(size: Vec2) -> bool {
    size.x < crate::MIN_SIZE[0] - 1.0 || size.y < crate::MIN_SIZE[1] - 1.0
}

/// The frame around the window's inside (points).
fn frame(ctx: &egui::Context) -> Vec2 {
    ctx.input(|i| {
        let vp = i.viewport();
        vp.outer_rect.zip(vp.inner_rect).map_or(Vec2::ZERO, |(o, i)| o.size() - i.size())
    })
}

/// What the app can ask about the monitors (the system's; made up in tests).
#[derive(Clone, Copy)]
struct Screens {
    /// Whether some of a rectangle (physical pixels) is on a connected monitor.
    on_a_monitor: fn(Rect) -> bool,
    /// The window's monitor less the taskbar, in physical pixels.
    work_area: fn() -> Option<Rect>,
}

const SYSTEM: Screens = Screens { on_a_monitor: |_| true, work_area: || None };

/// A remembered strip size, within the limits (they may have changed since).
fn clamp_size(p: Place) -> Place {
    let w = p.w.clamp(MIN_W, MAX_W);
    Place { w, h: height(w), ..p }
}

/// The inner size (points) for a window going to `target` at the app's zoom now. The full
/// window keeps its size in pixels; the mini player keeps its size in points, in its limits,
/// as its height is set in points. Kept in pixels, a strip saved at 100% came out short at
/// 125%, with the controls on the artists: Windows doesn't hold a window asked for a size
/// to its limits.
fn go_size(target: Place, zoom: f32, mini: bool) -> Vec2 {
    if mini { clamp_size(target).size() } else { target.size_at(zoom) }
}

/// Where `go` moves the window: the place's corner in points. macOS places it in the
/// target monitor's points; Windows and X11 scale it by the window's current scale
/// before winit takes it as physical pixels.
fn place_pos(target: Place, zoom: f32, current_ppp: f32) -> Pos2 {
    let ppp = if cfg!(target_os = "macos") { target.scale * zoom } else { current_ppp };
    pos2(target.x, target.y) / ppp
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Waiting for a maximized full window to come down, so its normal place is known.
    Unmaximize,
    /// Move and resize now.
    Resize,
    /// Moved onto a monitor with another scale: size it once the window has that scale.
    Rescale(Place),
    /// Waiting for the window to reach its new size (None: to be maximized) before the
    /// new layout shows.
    Settle(Option<Vec2>),
}

struct Switch {
    to_mini: bool,
    step: Step,
    since: f64,
    /// The window's size when it began.
    from: Vec2,
}

/// What to draw this frame.
#[derive(Clone, Copy, PartialEq)]
pub enum Layout {
    Full,
    Mini,
    /// Just the background: mid-switch, the window no longer fits the old layout and
    /// doesn't have the new one's size yet.
    Blank,
}

pub struct Mini {
    /// Activation behavior of the full macOS window, saved while showing the mini player.
    #[cfg(target_os = "macos")]
    full_prevents_activation: Option<bool>,
    /// Hears the pointer over the mini player while another app is in front.
    #[cfg(target_os = "macos")]
    hover_area: Option<objc2::rc::Retained<objc2_app_kit::NSTrackingArea>>,
    /// The window is held to the picture's shape (`sync_shape`).
    #[cfg(target_os = "macos")]
    shaped: bool,
    swipe: swipe::Swipe,
    /// The strip is showing.
    on: bool,
    pub pinned: bool,
    /// The full window was last put above others (`sync_full_level`).
    full_on_top: bool,
    /// A pinned mini player is on every desktop (macOS Space).
    #[cfg(target_os = "macos")]
    pub all_spaces: bool,
    /// The window's own desktop assignment, saved while the pinned mini player is on every Space.
    #[cfg(target_os = "macos")]
    full_spaces: Option<objc2_app_kit::NSWindowCollectionBehavior>,
    /// A two-finger swipe over it moves it to a screen corner, instead of scrolling.
    pub swipe_to_corner: bool,
    /// The strip's last place.
    place: Option<Place>,
    /// The full window's, from before it shrank, and whether it was maximized.
    full: Option<(Place, bool)>,
    was_maximized: bool,
    switch: Option<Switch>,
    /// A switch asked for, started once the window is ready.
    wanted: Option<bool>,
    /// When the current layout appeared, for its fade-in.
    shown_at: f64,
    /// The scale the size limits were last sent at: winit keeps them in pixels.
    limits_scale: Option<f32>,
    screens: Screens,
    /// The full window's normal place after coming back maximized, until it's restored down.
    restored_max: Option<Place>,
    /// A full window size below the minimum, since when it's had it, and whether it's been
    /// asked to grow from it (once).
    small: Option<(Vec2, f64, bool)>,
    /// The full window's place to save once it's been below the minimum (and whether it's
    /// maximized): eframe only notes the normal place when it saves, and keeps its last one
    /// while maximized, which would be the small one.
    repaired: Option<(Place, bool)>,
}

impl Mini {
    pub fn load(get: impl Fn(&str) -> Option<String>) -> Self {
        Mini {
            #[cfg(target_os = "macos")]
            full_prevents_activation: None,
            #[cfg(target_os = "macos")]
            hover_area: None,
            #[cfg(target_os = "macos")]
            shaped: false,
            swipe: Default::default(),
            on: false,
            #[cfg(target_os = "macos")]
            full_spaces: None,
            #[cfg(target_os = "macos")]
            all_spaces: get("mini_all_spaces").is_none_or(|v| v == "1"),
            full_on_top: false,
            pinned: get("mini_pinned").map_or(PINNED_BY_DEFAULT, |v| v == "1"),
            swipe_to_corner: get("mini_swipe_to_corner").is_some_and(|v| v == "1"),
            place: get(PLACE_KEY).and_then(|v| serde_json::from_str::<Place>(&v).ok()).map(clamp_size),
            full: None,
            was_maximized: false,
            switch: None,
            wanted: None,
            shown_at: f64::NEG_INFINITY,
            limits_scale: None,
            screens: SYSTEM,
            restored_max: None,
            small: None,
            repaired: None,
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        storage.set_string("mini_pinned", if self.pinned { "1" } else { "0" }.into());
        #[cfg(target_os = "macos")]
        storage.set_string("mini_all_spaces", if self.all_spaces { "1" } else { "0" }.into());
        storage.set_string("mini_swipe_to_corner", if self.swipe_to_corner { "1" } else { "0" }.into());
        if let Some(p) = &self.place {
            storage.set_string(PLACE_KEY, serde_json::to_string(p).unwrap_or_default());
        }
    }

    /// Ask for the strip (true) or the full window; started by [`Mini::take_request`].
    pub fn request(&mut self, on: bool) {
        self.wanted = Some(on);
    }

    /// The switch to start now, if any (not while one runs).
    pub fn take_request(&mut self) -> Option<bool> {
        if self.switch.is_some() {
            return None;
        }
        self.wanted.take()
    }

    /// Where it's headed once queued switches are done: what Ctrl+M flips.
    pub fn target(&self) -> bool {
        self.wanted.unwrap_or_else(|| self.active())
    }

    /// The strip is showing or on its way.
    pub fn active(&self) -> bool {
        self.switch.as_ref().map_or(self.on, |s| s.to_mini)
    }

    /// The strip is showing, or the window is switching either way: the full window's
    /// pages and now playing aren't up.
    pub fn busy(&self) -> bool {
        self.on || self.switch.is_some()
    }

    /// The strip is showing (not mid-switch).
    pub fn showing(&self) -> bool {
        self.on && self.switch.is_none()
    }

    /// The old layout stays until the window starts changing size.
    pub fn layout(&self, ctx: &egui::Context) -> Layout {
        match &self.switch {
            Some(sw) if (ctx.content_rect().size() - sw.from).length() > 1.0 => Layout::Blank,
            _ if self.on => Layout::Mini,
            _ => Layout::Full,
        }
    }

    /// The full window's place in eframe's format, while eframe's own would be wrong: with
    /// the strip up or on its way back (eframe's is the strip's), and while the full window
    /// is still maximized after it (eframe took the strip's as its normal size).
    pub fn full_window(&self) -> Option<String> {
        if self.active() || self.switch.is_some() {
            return self.full.map(|(p, max)| p.eframe_window(max));
        }
        self.restored_max.map(|p| p.eframe_window(true)).or_else(|| self.repaired.map(|(p, max)| p.eframe_window(max)))
    }

    /// The new layout fades in from `base` (the background's own colour): drawn over
    /// everything, since pages and popups paint on layers of their own.
    pub fn fade_in(&self, ctx: &egui::Context, now: f64, base: Color32) {
        if theme::anim_off() {
            return;
        }
        let t = ((now - self.shown_at) / theme::secs(0.18)).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            return;
        }
        ctx.request_repaint();
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("mini-fade"));
        ctx.layer_painter(layer).rect_filled(ctx.content_rect(), 0.0, base.gamma_multiply(1.0 - theme::ease_out(t)));
    }

    /// While macOS leaves the other app in front, a click can't be the reason
    /// focus came back. It shouldn't keep the window small on the next Cmd+Tab.
    pub(super) fn clicks_activate(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.full_prevents_activation.is_none();
        #[cfg(not(target_os = "macos"))]
        true
    }

    #[cfg(target_os = "macos")]
    pub(super) fn sync_click_activation(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use objc2::runtime::NSObjectProtocol;
        use objc2::{AllocAnyThread, msg_send, sel};
        use objc2_app_kit::{NSTrackingArea, NSTrackingAreaOptions as Track, NSView};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if self.showing() == self.full_prevents_activation.is_some() {
            return;
        }
        let Ok(handle) = frame.window_handle() else { return };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return };
        // SAFETY: eframe lends its root view on the UI thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let Some(window) = view.window() else { return };

        // The root NSWindow already exists. AppKit applies the nonactivating NSPanel
        // style at creation, so preserve and restore the window's click behavior directly.
        if window.respondsToSelector(sel!(_preventsActivation)) && window.respondsToSelector(sel!(_setPreventsActivation:)) {
            // SAFETY: checked the BOOL getter and setter on this main-thread window.
            unsafe {
                let value = self.full_prevents_activation.take().unwrap_or_else(|| {
                    let original: bool = msg_send![&*window, _preventsActivation];
                    self.full_prevents_activation = Some(original);
                    true
                });
                let _: () = msg_send![&*window, _setPreventsActivation: value];
            }
            // The pointer's moves only reach the key window, which a mini player whose
            // clicks don't activate the app never becomes: with another app in front,
            // pointing at it wouldn't bring out its buttons. Tracked whichever app is active.
            match self.hover_area.take() {
                Some(area) => view.removeTrackingArea(&area),
                None => {
                    let options = Track::MouseEnteredAndExited | Track::MouseMoved | Track::ActiveAlways | Track::InVisibleRect;
                    // SAFETY: the view takes its own area's events, and no user info is passed.
                    let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), objc2_foundation::NSRect::ZERO, options, Some(view.as_ref()), None) };
                    view.addTrackingArea(&area);
                    self.hover_area = Some(area);
                }
            }
            // A click on the mini player didn't make this the active app, so the full
            // window would come back behind the one in front.
            if !self.showing() {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        }
    }

    /// Switch to the strip or back. The full window leaves full screen first (the caller's).
    pub fn toggle(&mut self, ctx: &egui::Context, now: f64) {
        if self.switch.is_some() {
            return;
        }
        let to_mini = !self.on;
        // The switch keeps the full window's place from here.
        self.repaired = None;
        // The window's title follows (`App::sync_title`).
        let mut step = Step::Resize;
        if to_mini {
            self.was_maximized = ctx.input(|i| i.viewport().maximized == Some(true));
            if self.was_maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
                step = Step::Unmaximize;
            }
        }
        self.switch = Some(Switch { to_mini, step, since: now, from: ctx.content_rect().size() });
        ctx.request_repaint();
    }

    /// Settings › Window › Keep the window on top, for the full window: the mini player has
    /// its own pin.
    pub(super) fn sync_full_level(&mut self, ctx: &egui::Context, on_top: bool, in_tray: bool) {
        // `resize` sets the level both ways, and leaves the full window at the normal one.
        if self.active() || self.switch.is_some() {
            self.full_on_top = false;
            return;
        }
        // X11 window managers forget it for a hidden window: put there again once it's back.
        if in_tray {
            self.full_on_top &= !on_top;
            return;
        }
        if self.full_on_top != on_top {
            self.full_on_top = on_top;
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }));
        }
    }

    pub fn set_pinned(&mut self, ctx: &egui::Context, on: bool) {
        self.pinned = on;
        if self.active() {
            set_level(ctx, on);
        }
    }

    /// Dragged by an edge or a corner, it keeps the picture's shape.
    #[cfg(target_os = "macos")]
    pub(super) fn sync_shape(&mut self, frame: &eframe::Frame) {
        use objc2_app_kit::NSView;
        use objc2_foundation::NSSize;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if self.showing() == self.shaped {
            return;
        }
        let Ok(handle) = frame.window_handle() else { return };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
        // SAFETY: the frame lends the main window's view on its UI thread.
        let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        let Some(window) = view.window() else { return };
        self.shaped = self.showing();
        if self.shaped {
            window.setContentAspectRatio(NSSize::new(16.0, 9.0));
        } else {
            // Which undoes a shape set before.
            window.setContentResizeIncrements(NSSize::new(1.0, 1.0));
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn sync_spaces(&mut self, frame: &eframe::Frame) {
        use objc2_app_kit::{NSView, NSWindowCollectionBehavior as Behavior};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        // Only a mini player kept on top follows every Space; unpinned, it stays on its own.
        let all_spaces = self.showing() && self.pinned && self.all_spaces;
        if all_spaces == self.full_spaces.is_some() {
            return;
        }
        let Ok(handle) = frame.window_handle() else { return };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
        // SAFETY: the frame lends the main window's view on its UI thread.
        let view = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        let Some(window) = view.window() else { return };

        let current = window.collectionBehavior();
        let assignment = Behavior::CanJoinAllSpaces | Behavior::MoveToActiveSpace;
        let spaces = if let Some(saved) = self.full_spaces.take() {
            saved
        } else {
            self.full_spaces = Some(current & assignment);
            Behavior::CanJoinAllSpaces
        };
        let next = (current - assignment) | spaces;
        if next != current {
            window.setCollectionBehavior(next);
        }
    }

    /// Once a frame: drive a switch, note the strip's place, keep the size limits right.
    /// `fullscreen`: the app's own full screen, which winit doesn't know of.
    pub fn tick(&mut self, ctx: &egui::Context, now: f64, fullscreen: bool) {
        let scale = ctx.input(|i| i.viewport().native_pixels_per_point);
        // winit keeps the limits in pixels: again after a move to another scale or a zoom.
        if self.limits_scale.is_some_and(|s| s != ctx.pixels_per_point()) && self.switch.is_none() {
            self.limits(ctx, self.on);
            // Nor through a zoom: the strip is asked for its own size again.
            if self.on && let Some(p) = self.place {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(clamp_size(p).size()));
            }
        }
        if self.restored_max.is_some() && self.switch.is_none() && ctx.input(|i| i.viewport().maximized == Some(false)) {
            self.restored_max = None;
        }
        let (minimized, maximized) = ctx.input(|i| (i.viewport().minimized == Some(true), i.viewport().maximized == Some(true)));
        // Win+Up or a drag onto the screen's top edge: the strip has one height.
        if self.showing() && maximized && !minimized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        // Minimized, the platform says no place (and the strip's isn't one maximized).
        if self.showing()
            && !minimized
            && !maximized
            && let Some(p) = Place::current(ctx).filter(|p| p.w >= MIN_W - 1.0)
        {
            self.place = Some(clamp_size(p));
        }
        // Full screen fills the monitor whatever the zoom: no minimum then.
        let fullscreen = fullscreen || ctx.input(|i| i.viewport().fullscreen == Some(true));
        if !self.on && self.switch.is_none() && !minimized && !fullscreen {
            self.keep_full_place(ctx, maximized);
            if !maximized {
                self.grow_full(ctx, now);
            }
        }
        let Some(sw) = &mut self.switch else { return };
        ctx.request_repaint_after(Duration::from_millis(16));
        let waited = now - sw.since;
        let to_mini = sw.to_mini;
        let next = match sw.step {
            Step::Unmaximize => {
                let down = ctx.input(|i| i.viewport().maximized != Some(true));
                // Its normal place, at once: closing before the next step still saves it.
                if down {
                    self.full = Place::current(ctx).map(|p| (self.full_place(p, frame(ctx)), true));
                }
                (down || waited > 0.5).then_some(Step::Resize)
            }
            Step::Resize => Some(self.resize(ctx, to_mini)),
            Step::Rescale(target) => (scale.is_some_and(|s| (s - target.scale).abs() < 0.01) || waited > 0.6).then(|| {
                self.limits(ctx, to_mini);
                let size = go_size(target, ctx.zoom_factor(), to_mini);
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                Step::Settle(Some(size))
            }),
            Step::Settle(size) => {
                let done = match size {
                    Some(size) => (ctx.content_rect().size() - size).length() < 2.0,
                    None => ctx.input(|i| i.viewport().maximized == Some(true)),
                };
                if done || waited > 0.4 {
                    log::info!("{}: {:?}{}", if to_mini { "mini player" } else { "full window" }, Place::current(ctx), if done { "" } else { " (timed out)" });
                    self.on = to_mini;
                    if !to_mini {
                        self.restored_max = self.full.take().filter(|(_, max)| *max).map(|(p, _)| p);
                    }
                    self.switch = None;
                    self.shown_at = now;
                    return;
                }
                None
            }
        };
        if let (Some(step), Some(sw)) = (next, &mut self.switch) {
            sw.step = step;
            sw.since = now;
        }
    }

    /// Whether a place is (at least partly) on a connected monitor. Test runs live off-screen.
    fn visible(&self, p: Place, frame: Vec2) -> bool {
        // Its top middle, where it can be grabbed: a sliver on screen isn't enough.
        let r = p.rect_px(frame);
        let grip = Rect::from_center_size(pos2(r.center().x, r.top() + 12.0 * p.scale), vec2(r.width().min(120.0 * p.scale), 16.0 * p.scale));
        std::env::var_os("FLICK_BACKGROUND").is_some() || (self.screens.on_a_monitor)(grip)
    }

    /// The full window's place to go back to. One below its minimum size (the strip's
    /// own, when a window maximized from the strip is restored down) is never kept: the
    /// default size, fitted to the monitor and centered on it, instead.
    fn full_place(&self, p: Place, frame: Vec2) -> Place {
        if !too_small(p.size()) {
            return p;
        }
        let min = Vec2::from(crate::MIN_SIZE);
        // Test runs stay off-screen, where they are.
        match (self.screens.work_area)().filter(|_| std::env::var_os("FLICK_BACKGROUND").is_none()) {
            Some(area) => {
                let room = area.size() / (p.scale * p.zoom) - frame;
                let size = Vec2::from(crate::DEFAULT_SIZE).min(room * 0.9).max(min);
                centered(area, size, frame, p.scale, p.zoom)
            }
            None => Place { w: p.w.max(min.x), h: p.h.max(min.y), ..p },
        }
    }

    /// Once the full window has been below its minimum size, the place to save for it: a
    /// fitted one while it's that small, then wherever it goes.
    fn keep_full_place(&mut self, ctx: &egui::Context, maximized: bool) {
        if maximized {
            if let Some((_, max)) = &mut self.repaired {
                *max = true;
            }
            return;
        }
        if self.repaired.is_none() && !too_small(ctx.content_rect().size()) {
            return;
        }
        self.repaired = Place::current(ctx).map(|p| (self.full_place(p, frame(ctx)), false));
    }

    /// A full window below its minimum size grows to it, kept on its monitor. Windows
    /// doesn't hold a window restored down from maximized to its minimum, so one whose
    /// normal size is the strip's shows the full layout squeezed into it. It waits for the
    /// size to hold a moment: at launch, a saved one too small is already being reset.
    fn grow_full(&mut self, ctx: &egui::Context, now: f64) {
        let size = ctx.content_rect().size();
        if !too_small(size) {
            self.small = None;
            return;
        }
        match self.small {
            Some((s, _, true)) if s == size => return,
            Some((s, since, false)) if s == size && now - since >= 0.2 => {}
            held => {
                if held.is_none_or(|(s, ..)| s != size) {
                    self.small = Some((size, now, false));
                }
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
        }
        self.small = Some((size, now, true));
        let target = size.max(Vec2::from(crate::MIN_SIZE));
        log::info!("full window {size:?} is below the minimum size; growing to {target:?}");
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(target));
        // Test runs stay off-screen, where they are.
        if std::env::var_os("FLICK_BACKGROUND").is_some() {
            return;
        }
        if let (Some(here), Some(area)) = (Place::current(ctx), (self.screens.work_area)()) {
            let outer = (target + frame(ctx)) * here.scale * here.zoom;
            let at = pos2(here.x, here.y);
            let to = at.min(area.max - outer).max(area.min);
            if to != at {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(to / ctx.pixels_per_point()));
            }
        }
    }

    /// Move and size the window for the new mode; the step to wait in after.
    fn resize(&mut self, ctx: &egui::Context, to_mini: bool) -> Step {
        let now_place = Place::current(ctx);
        let full_frame = frame(ctx);
        let hide_frame = cfg!(target_os = "macos");
        let frame = if to_mini && hide_frame { Vec2::ZERO } else { full_frame };
        #[cfg(target_os = "macos")]
        titlebar::set_mini(to_mini);
        if to_mini {
            self.full = now_place.map(|p| (self.full_place(p, full_frame), self.was_maximized));
            let target = match (self.place, now_place) {
                // Test runs stay off-screen, where they are; FLICK_MINI_W tries other widths.
                (_, Some(here)) if std::env::var_os("FLICK_BACKGROUND").is_some() => {
                    let w = std::env::var("FLICK_MINI_W").ok().and_then(|w| w.parse().ok()).unwrap_or(SIZE.x);
                    clamp_size(Place { w, h: SIZE.y, ..here })
                }
                (Some(p), _) if self.visible(p, frame) => p,
                (_, here) => {
                    let scale = here.map_or(1.0, |h| h.scale);
                    // Not Windows: the bottom right of the full window, where the player bar was.
                    let area = (self.screens.work_area)()
                        .or_else(|| here.map(|h| h.rect_px(frame)))
                        .unwrap_or(Rect::from_min_size(Pos2::ZERO, SIZE * scale));
                    corner_place(area, frame, scale, ctx.zoom_factor())
                }
            };
            set_level(ctx, self.pinned);
            self.go(ctx, target, false, true)
        } else {
            if let Some(p) = now_place {
                self.place = Some(clamp_size(p));
            }
            set_level(ctx, false);
            self.restore_full(ctx, now_place, frame)
        }
    }

    /// The full window's place to go back to, after the strip has gone.
    fn restore_full(&mut self, ctx: &egui::Context, now_place: Option<Place>, frame: Vec2) -> Step {
        // Kept until the window has settled: a save meanwhile still writes it.
        match self.full {
            Some((p, max)) if self.visible(p, frame) => self.go(ctx, p, max, false),
            // Its monitor is gone: its size, in the middle of the strip's monitor.
            full => {
                let zoom = ctx.zoom_factor();
                let size = full.map_or(Vec2::from(crate::DEFAULT_SIZE), |(p, _)| p.size_at(zoom));
                let max = full.is_some_and(|(_, max)| max);
                match ((self.screens.work_area)(), now_place) {
                    (Some(area), Some(here)) => {
                        // Its new place is the one to save (and restore down to).
                        let target = centered(area, size, frame, here.scale, zoom);
                        self.full = Some((target, max));
                        self.go(ctx, target, max, false)
                    }
                    _ => {
                        self.limits(ctx, false);
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                        Step::Settle(Some(size))
                    }
                }
            }
        }
    }

    /// Move and size the window for `target`. On Windows, move first, then the limits
    /// (changing them can resize the window at once, which could carry it onto another
    /// monitor before the move), then the size. On macOS size first: a full window's old
    /// size at the target's corner can span two displays, and the system then keeps the
    /// small one on the wrong display.
    fn go(&mut self, ctx: &egui::Context, target: Place, maximize: bool, mini: bool) -> Step {
        let zoom = ctx.zoom_factor();
        let pos = place_pos(target, zoom, ctx.pixels_per_point());
        let size = go_size(target, zoom, mini);
        let scale = ctx.input(|i| i.viewport().native_pixels_per_point);
        #[cfg(target_os = "macos")]
        {
            self.limits(ctx, mini);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            if scale.is_some_and(|s| (s - target.scale).abs() >= 0.01) && !maximize {
                // Points mean another size there: wait for the move to land.
                return Step::Rescale(target);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            self.limits(ctx, mini);
            if scale.is_some_and(|s| (s - target.scale).abs() >= 0.01) && !maximize {
                // Points mean another size there: wait for the move to land.
                return Step::Rescale(target);
            }
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
        if maximize {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            return Step::Settle(None);
        }
        Step::Settle(Some(size))
    }

    /// The window's size limits for a mode. Shrinking sets them first, so the full
    /// window's minimum doesn't hold the strip up.
    fn limits(&mut self, ctx: &egui::Context, mini: bool) {
        if mini {
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(vec2(MIN_W, height(MIN_W))));
            ctx.send_viewport_cmd(ViewportCommand::MaxInnerSize(vec2(MAX_W, height(MAX_W))));
        } else {
            ctx.send_viewport_cmd(ViewportCommand::MaxInnerSize(Vec2::INFINITY));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::from(crate::MIN_SIZE)));
        }
        self.limits_scale = Some(ctx.pixels_per_point());
    }
}

/// The strip: the video, and over it while it's pointed at (or paused) its title, pin / full
/// window / close at the top right, back / play / on in the middle, and a seek line along the
/// bottom.
pub fn strip(app: &mut App, ui: &mut Ui, now: f64) {
    let ctx = ui.ctx().clone();
    let r = ctx.content_rect();
    // It moves the window; a double-click goes back to the full window.
    if titlebar::drag_strip(ui, r, "mini").double_clicked() {
        app.actions.push(Action::Mini(false));
    }
    let video = app.current().cloned();
    if video.is_some() {
        super::watch::picture(app, ui, r, 0.0, true, now);
    } else {
        app.player.show_at(None);
        ui.painter().rect_filled(r, 0.0, theme::panel(0.18));
        icon_at(ui, r.center(), icon::PLAY, 34.0, theme::text_faint());
    }
    super::controls::captions(app, ui, r, 0.0);
    super::controls::flashed(app, ui, r);
    // The wheel over it sets the volume, unless two fingers send it to a corner.
    if !app.mini.swipe_to_corner && !egui::Popup::is_any_open(ui.ctx()) {
        app.volume_wheel.cover(ui, r, false);
    }

    // Leave the title the full row until the window controls appear.
    let scope = ui.scope_id();
    // By a key, not the label: the pin's changes, and its focus has to stay.
    let btn_id = move |key: &str| scope.with(("mini-btn", key));
    let focused = ctx.memory(|m| m.focused()).is_some_and(|f| ["close", "full", "pin"].iter().any(|k| btn_id(k) == f));
    let over = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| r.contains(p));
    let idle = app.player.loaded() && !app.playing() && !app.buffering();
    let reveal = theme::anim_bool(&ctx, "mini-btns", over || focused || idle || app.seek_drag.is_some(), 0.15);
    let count = if own_close_button() { 3.0 } else { 2.0 };
    if reveal <= 0.0 {
        return;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("mini-over").max_rect(r));
    child.multiply_opacity(reveal);
    let ui = &mut child;
    super::shell::smooth_vgradient(ui.painter(), r.with_max_y(r.top() + 64.0), Color32::from_black_alpha(190), Color32::TRANSPARENT);
    super::shell::smooth_vgradient(ui.painter(), r.with_min_y(r.bottom() - 64.0), Color32::TRANSPARENT, Color32::from_black_alpha(190));

    text_at(ui, pos2(r.left() + 12.0, r.top() + 10.0), app.video_name(), theme::semibold(13.0), Color32::WHITE, (r.width() - 30.0 * count - 30.0).max(10.0));
    let mut bx = r.right() - 6.0;
    let mut top_btn = |ui: &mut Ui, glyph: char, key: &str, name: &str, close: bool, on: bool| -> bool {
        let b = Rect::from_min_size(pos2(bx - 28.0, r.top() + 6.0), Vec2::splat(28.0));
        bx -= 30.0;
        let resp = ui.interact(b, btn_id(key), Sense::click());
        let resp = named(resp, name).on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand);
        let down = resp.is_pointer_button_down_on();
        let fg = if cfg!(target_os = "macos") {
            let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() || resp.has_focus(), 0.12);
            theme::text().gamma_multiply(0.84 + 0.16 * h)
        } else {
            let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
            if h > 0.0 {
                let fill = if close { Color32::from_rgb(0xC4, 0x2B, 0x1C).gamma_multiply(h) } else { theme::glass(if down { 0.16 } else { 0.10 } * h) };
                ui.painter().rect_filled(b, 6.0, fill.gamma_multiply(reveal));
            }
            let idle = if on { theme::text() } else { theme::text_dim() };
            theme::lerp_color(idle, if close { Color32::WHITE } else { theme::text() }, h)
        };
        icon_at(ui, b.center(), glyph, if down { 13.0 } else { 14.0 }, fg.gamma_multiply(reveal));
        if resp.has_focus() {
            ui.painter().rect_stroke(b.shrink(1.0), 6.0, egui::Stroke::new(1.5, theme::text()), egui::StrokeKind::Inside);
        }
        // Not while still hidden: a quick click there was meant for the strip.
        resp.clicked() && (reveal > 0.5 || resp.has_focus())
    };
    // The system's frame has its own close button.
    if own_close_button() && top_btn(ui, icon::X, "close", crate::tr!("ui-close"), true, false) {
        close_window(app, &ctx);
    }
    if top_btn(ui, icon::MAXIMIZE_2, "full", &crate::tr!("player-with-shortcut", action = crate::tr!("player-full-window"), key = "Ctrl+M"), false, false) {
        app.actions.push(Action::Mini(false));
    }
    let pinned = app.mini.pinned;
    if top_btn(ui, if pinned { icon::PIN } else { icon::PIN_OFF }, "pin", if pinned { crate::tr!("ui-unpin-window") } else { crate::tr!("settings-keep-on-top") }, false, pinned) {
        app.mini.set_pinned(&ctx, !pinned);
    }

    // Play in the middle, 10 s back and on beside it, then the video before and the next; the
    // volume at the bottom left, the time right.
    let c = r.center();
    let enabled = video.is_some();
    if enabled {
        let step = (r.width() * 0.15).clamp(46.0, 74.0);
        super::controls::beside(app, ui, c, step, 38.0);
    }
    let playing = app.playing();
    let pr = Rect::from_center_size(c, Vec2::splat(48.0));
    let presp = named(ui.interact(pr, ui.scope_id().with("mini-play"), Sense::click()), if playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") }).on_hover_cursor(egui::CursorIcon::PointingHand);
    let ph = theme::anim_bool(&ctx, presp.id.with("h"), presp.hovered(), 0.15);
    let scale = if presp.is_pointer_button_down_on() { 0.92 } else { 1.0 + 0.05 * ph };
    ui.painter().circle_filled(c, 24.0 * scale, Color32::from_black_alpha(150));
    play_glyph(app, ui, c, 1.5, Color32::WHITE, now);
    if presp.clicked() && enabled {
        app.toggle();
    }

    // Volume: click to mute, scroll to change.
    let vol = app.player.volume();
    let vpos = pos2(r.left() + 24.0, r.bottom() - 27.0);
    let vresp = ui.interact(Rect::from_center_size(vpos, Vec2::splat(32.0)), ui.scope_id().with("mini-vol"), Sense::click());
    let pct = crate::tr!("player-volume-level", percent = (vol * 100.0).round());
    let vresp = named(vresp, crate::tr!("ui-mute")).on_hover_text(pct).on_hover_cursor(egui::CursorIcon::PointingHand);
    let vh = theme::anim_bool(&ctx, vresp.id.with("h"), vresp.hovered(), 0.15);
    ui.painter().circle_filled(vpos, 16.0, theme::glass(0.1 * vh));
    let vglyph = if vol == 0.0 { icon::VOLUME_X } else if vol < 0.5 { icon::VOLUME_1 } else { icon::VOLUME_2 };
    icon_at(ui, vpos, vglyph, 17.0, theme::lerp_color(theme::text_dim(), theme::text(), vh));
    if vresp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            app.player.set_volume((vol + scroll * app.volume_per_px()).clamp(0.0, 1.0));
        }
    }
    if vresp.clicked() {
        app.toggle_mute();
    }

    let total = app.length();
    if total > 0.0 {
        let g = widgets::time_galley(ui, &super::fmt_running(app.shown_position(), total, app.time_left), theme::semibold(12.0), Color32::WHITE);
        ui.painter().galley(pos2(r.right() - 12.0 - g.size().x, r.bottom() - 27.0 - g.size().y / 2.0), g, Color32::WHITE);
    }
    seek_line(app, ui, r);
}

/// What's on the play button, `k` times the strip's size: play, pause or a spinner.
fn play_glyph(app: &App, ui: &Ui, c: Pos2, k: f32, glyph: Color32, now: f64) {
    let morph = theme::anim_bool(ui.ctx(), "mini-play-morph", app.playing() || app.buffering(), 0.18);
    if app.buffering() {
        let a = now as f32 * 6.0;
        let pts = (0..20).map(|i| c + vec2((a + i as f32 * 0.22).cos(), (a + i as f32 * 0.22).sin()) * 7.0 * k).collect();
        ui.painter().add(egui::Shape::Path(egui::epaint::PathShape::line(pts, egui::epaint::PathStroke::new(2.0, glyph))));
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    } else if morph > 0.5 {
        widgets::pause_bars(ui, c, 6.5 * k * (2.0 * morph - 1.0).max(0.4), glyph);
    } else {
        widgets::play_triangle(ui, c, 7.0 * k * (1.0 - 2.0 * morph).max(0.4), glyph);
    }
}

fn own_close_button() -> bool {
    cfg!(target_os = "macos")
}

/// What the mini player's × does.
fn close_window(app: &mut App, ctx: &egui::Context) {
    match CLOSE {
        CloseButton::LikeFullWindow => ctx.send_viewport_cmd(ViewportCommand::Close),
        CloseButton::Expand => app.actions.push(Action::Mini(false)),
    }
}

/// A line along the bottom; thicker on hover, with the time under the pointer.
fn seek_line(app: &mut App, ui: &mut Ui, r: Rect) {
    let total = app.length();
    let pos = app.shown_position();
    let hit = Rect::from_min_max(pos2(r.left(), r.bottom() - 10.0), r.max);
    let resp = ui.interact(hit, ui.scope_id().with("mini-seek"), Sense::click_and_drag());
    let resp = if total > 0.0 { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    resp.widget_info(|| egui::WidgetInfo::slider(total > 0.0, pos as f64, crate::tr!("ui-seek")));
    app.seek_wheel.hover(&resp);
    let h = theme::anim_bool(ui.ctx(), "mini-seek-h", total > 0.0 && (resp.hovered() || resp.dragged()), 0.15);
    let thick = 4.0 + 2.0 * h;
    let line = Rect::from_min_max(pos2(r.left(), r.bottom() - thick), r.max);
    ui.painter().rect_filled(line, 0.0, theme::glass(0.2));
    let frac = if total > 0.0 { pos / total } else { 0.0 };
    ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * frac, thick)), 0.0, app.accent_color());
    let at = |p: Pos2| ((p.x - r.left()) / r.width()).clamp(0.0, 1.0) * total;
    if h > 0.0
        && let Some(p) = resp.hover_pos().or(resp.interact_pointer_pos())
    {
        // With the time left on, what would be left from there.
        let txt = super::fmt_running(at(p), total, app.time_left);
        let g = widgets::time_galley(ui, &txt, theme::semibold(11.5), Color32::WHITE);
        let half = g.size().x / 2.0 + 6.0;
        let x = p.x.clamp(r.left() + half + 2.0, r.right() - half - 2.0);
        let bg = Rect::from_center_size(pos2(x, line.top() - 13.0), g.size() + vec2(12.0, 5.0));
        ui.painter().rect_filled(bg, theme::menu_radius() as f32, theme::shade(0.8).gamma_multiply(h));
        ui.painter().galley(bg.min + vec2(6.0, 2.5), g, Color32::WHITE.gamma_multiply(h));
    }
    if total > 0.0
        && let Some(p) = resp.interact_pointer_pos()
    {
        if resp.dragged_by(egui::PointerButton::Primary) {
            app.seek_drag = Some(at(p));
        }
        if resp.drag_stopped_by(egui::PointerButton::Primary) || resp.clicked() {
            app.seek_drag = None;
            app.actions.push(Action::Seek(at(p)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_place_is_the_work_areas_corner() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(2560.0, 1400.0));
        let p = corner_place(area, Vec2::ZERO, 1.0, 1.0);
        assert_eq!((p.x, p.y, p.w, p.h), (2560.0 - 400.0 - 16.0, 1400.0 - 225.0 - 16.0, SIZE.x, SIZE.y));
        // Scaled: pixels grow with the scale, points don't.
        let p = corner_place(area, vec2(0.0, 0.0), 1.5, 1.0);
        assert_eq!((p.x, p.y, p.w), (2560.0 - 600.0 - 24.0, (1400.0_f32 - 337.5 - 24.0).round(), SIZE.x));
        // A second monitor left of the main one has negative coordinates.
        let left = Rect::from_min_max(pos2(-1920.0, 100.0), pos2(0.0, 1140.0));
        let p = corner_place(left, vec2(2.0, 2.0), 1.0, 1.0);
        assert_eq!((p.x, p.y), (-402.0 - 16.0, 1140.0 - 227.0 - 16.0));
        // Never past the area's top left, however small it is.
        let tiny = Rect::from_min_max(pos2(10.0, 20.0), pos2(200.0, 50.0));
        let p = corner_place(tiny, Vec2::ZERO, 1.0, 1.0);
        assert_eq!((p.x, p.y), (10.0, 20.0));
        // Zoomed in, a point is bigger: the strip still ends at the margin.
        let p = corner_place(area, Vec2::ZERO, 1.0, 2.0);
        assert_eq!((p.x, p.y, p.zoom), (2560.0 - 800.0 - 16.0, 1400.0 - 450.0 - 16.0, 2.0));
    }

    #[test]
    fn a_lost_full_window_is_centred() {
        let area = Rect::from_min_max(pos2(1920.0, 0.0), pos2(3840.0, 1040.0));
        let p = centered(area, vec2(1200.0, 780.0), Vec2::ZERO, 1.0, 1.0);
        assert_eq!((p.x, p.y, p.w, p.h), (1920.0 + 360.0, 130.0, 1200.0, 780.0));
        // Bigger than the area: its top left stays on it.
        let p = centered(area, vec2(1000.0, 800.0), Vec2::ZERO, 2.0, 1.0);
        assert_eq!((p.x, p.y), (1920.0, 0.0));
    }

    #[test]
    fn a_full_window_below_its_minimum_is_never_kept() {
        let mut m = Mini::load(|_| None);
        m.screens = Screens { on_a_monitor: |_| true, work_area: || Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1920.0, 1040.0))) };
        let ok = Place { x: 10.0, y: 20.0, w: 900.0, h: 600.0, scale: 1.0, zoom: 1.0 };
        assert_eq!(m.full_place(ok, Vec2::ZERO), ok);
        // The strip's size: the default size, centered on the monitor.
        let strip = Place { w: SIZE.x, h: SIZE.y, ..ok };
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(1920.0, 1040.0));
        assert_eq!(m.full_place(strip, Vec2::ZERO), centered(area, vec2(1200.0, 780.0), Vec2::ZERO, 1.0, 1.0));
        // A small monitor: what fits, never below the minimum.
        m.screens.work_area = || Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 700.0)));
        let p = m.full_place(strip, Vec2::ZERO);
        assert_eq!((p.w, p.h), (900.0, 630.0));
        m.screens.work_area = || Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 500.0)));
        assert_eq!(m.full_place(strip, Vec2::ZERO).size(), Vec2::from(crate::MIN_SIZE));
        // No monitor to go by: its place, at least the minimum size.
        m.screens.work_area = || None;
        assert_eq!(m.full_place(strip, Vec2::ZERO), Place { w: 760.0, h: 480.0, ..strip });
        // Once repaired, that place is what's saved, maximized or not; a switch takes over.
        assert_eq!(m.full_window(), None);
        m.repaired = Some((ok, true));
        assert_eq!(m.full_window(), Some(ok.eframe_window(true)));
        m.restored_max = Some(strip);
        assert_eq!(m.full_window(), Some(strip.eframe_window(true)));
    }

    #[test]
    fn remembered_sizes_stay_in_limits() {
        let p = Place { x: 5.0, y: 6.0, w: 2000.0, h: 300.0, scale: 1.25, zoom: 1.0 };
        assert_eq!(clamp_size(p), Place { w: MAX_W, h: height(MAX_W), ..p });
        assert_eq!(clamp_size(Place { w: 10.0, ..p }).w, MIN_W);
    }

    /// A saved place moves using the scale the platform takes the position in: its own
    /// monitor's on macOS, the current window's elsewhere.
    #[test]
    fn a_place_moves_in_the_scale_the_platform_uses() {
        let on_2x = Place { x: 3000.0, y: 900.0, w: 292.0, h: 58.0, scale: 2.0, zoom: 1.0 };
        #[cfg(target_os = "macos")]
        {
            assert_eq!(place_pos(on_2x, 1.0, 1.5), pos2(1500.0, 450.0));
            assert_eq!(place_pos(on_2x, 2.0, 1.5), pos2(750.0, 225.0));
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(place_pos(on_2x, 1.0, 1.5), pos2(2000.0, 600.0));
            assert_eq!(place_pos(on_2x, 2.0, 3.0), pos2(1000.0, 300.0));
        }
    }

    #[test]
    fn a_strip_saved_at_another_zoom_keeps_its_height() {
        // Saved at 100% (with a short height, as one could be), opened at 125%: the same
        // size in points, so it doesn't creep over zoom round trips, and its own height.
        let p = Place { x: 0.0, y: 0.0, w: 500.0, h: 89.6, scale: 1.0, zoom: 1.0 };
        assert_eq!(go_size(p, 1.25, true), vec2(500.0, 281.0));
        assert_eq!(go_size(Place { zoom: 1.25, ..p }, 1.0, true), vec2(500.0, 281.0));
        // And in its width limits.
        assert_eq!(go_size(Place { w: 10.0, ..p }, 1.25, true), vec2(MIN_W, 135.0));
        // The full window keeps its size in pixels.
        assert_eq!(go_size(Place { w: 1250.0, h: 1000.0, ..p }, 1.25, false), vec2(1000.0, 800.0));
    }

    #[test]
    fn full_window_is_saved_in_eframes_format() {
        let p = Place { x: 814.0, y: -183.0, w: 1200.0, h: 812.0, scale: 1.0, zoom: 1.0 };
        assert_eq!(
            p.eframe_window(false),
            "(normal_geometry:(outer_position_pixels:Some((x:814.0,y:-183.0)),scale_factor:1.0,inner_size_points:(x:1200.0,y:812.0)),fullscreen:false,maximized:false)"
        );
        let s = p.eframe_window(true);
        assert!(s.ends_with("maximized:true)"));
    }

    #[test]
    fn places_round_trip_through_settings() {
        let p = Place { x: -1500.0, y: 900.0, w: 420.0, h: height(420.0), scale: 1.5, zoom: 1.25 };
        let back: Place = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
        // Saved before places had a zoom: unzoomed.
        let old: Place = serde_json::from_str(r#"{"x":1.0,"y":2.0,"w":400.0,"h":112.0,"scale":1.0}"#).unwrap();
        assert_eq!(old.zoom, 1.0);
        // A full window kept at 100% comes back the same size in pixels at 125%.
        assert_eq!(Place { w: 1250.0, h: 1000.0, zoom: 1.0, ..p }.size_at(1.25), vec2(1000.0, 800.0));
        let m = Mini::load(|k| (k == "mini_window").then(|| serde_json::to_string(&p).unwrap()));
        assert_eq!(m.place, Some(p));
        assert_eq!(m.pinned, PINNED_BY_DEFAULT);
        let m = Mini::load(|k| (k == "mini_pinned").then(|| "0".to_owned()));
        assert!(!m.pinned && m.place.is_none() && !m.active());
        #[cfg(target_os = "macos")]
        {
            assert!(Mini::load(|_| None).all_spaces);
            assert!(!Mini::load(|k| (k == "mini_all_spaces").then(|| "0".to_owned())).all_spaces);
        }
        // Two-finger scrolling over it changes the volume unless swiping is turned on.
        assert!(!Mini::load(|_| None).swipe_to_corner);
        assert!(Mini::load(|k| (k == "mini_swipe_to_corner").then(|| "1".to_owned())).swipe_to_corner);
    }
}
